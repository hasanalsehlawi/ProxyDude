use crate::flow::{Edit, Flow, Message, Paused, State, decode_body, now};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::oneshot;

const MAX_FLOWS: usize = 1000;
const MAX_MESSAGES: usize = 1000;

#[derive(Default)]
struct Inner {
    /// Shared so that a search can read a snapshot without holding the lock.
    flows: VecDeque<Arc<Flow>>,
    resumers: HashMap<u64, oneshot::Sender<Edit>>,
    next_id: u64,
}

#[derive(Default)]
pub struct Store(Mutex<Inner>);

impl Store {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add(&self, mut flow: Flow) -> u64 {
        let mut inner = self.lock();
        inner.next_id += 1;
        flow.id = inner.next_id;
        // The cap is for captured traffic; opened files neither count nor push it out.
        let live = |f: &&Arc<Flow>| f.origin.is_empty();
        if flow.origin.is_empty() && inner.flows.iter().filter(live).count() >= MAX_FLOWS {
            let oldest = inner
                .flows
                .iter()
                .position(|f| f.origin.is_empty() && f.state != State::Paused);
            if let Some(oldest) = oldest {
                inner.flows.remove(oldest);
            }
        }
        let id = flow.id;
        inner.flows.push_back(Arc::new(flow));
        id
    }

    pub fn update(&self, id: u64, change: impl FnOnce(&mut Flow)) {
        let mut inner = self.lock();
        if let Ok(i) = inner.flows.binary_search_by_key(&id, |f| f.id) {
            change(Arc::make_mut(&mut inner.flows[i]));
        }
    }

    pub fn finish(&self, id: u64, error: Option<String>) {
        self.update(id, |f| {
            f.duration = Some(now().saturating_sub(f.time));
            f.state = if error.is_some() {
                State::Error
            } else {
                State::Done
            };
            f.error = error;
        });
    }

    pub fn message(&self, id: u64, message: Message) {
        self.update(id, |f| {
            if f.messages.len() < MAX_MESSAGES {
                f.messages.push(message);
            }
        });
    }

    pub fn get(&self, id: u64) -> Option<Flow> {
        self.lock().flows.iter().find(|f| f.id == id).map(|f| Flow::clone(f))
    }

    pub fn filter<T>(&self, query: &str, map: impl Fn(&Flow) -> T) -> Vec<T> {
        let q = query.to_lowercase();
        let has = |s: &str| s.to_lowercase().contains(&q);
        let found = |f: &Flow| {
            q.is_empty()
                || has(&f.method)
                || has(&f.url)
                || f.status.is_some_and(|s| has(&s.to_string()))
                || f.req_headers
                    .iter()
                    .chain(&f.res_headers)
                    .any(|(k, v)| has(k) || has(v))
                || decode_body(&f.req_body, &f.req_headers).is_some_and(|b| has(&b))
                || decode_body(&f.res_body, &f.res_headers).is_some_and(|b| has(&b))
                || f.messages.iter().any(|m| has(&m.text))
        };
        // Searching large bodies must not stall the proxy.
        let flows: Vec<Arc<Flow>> = self.lock().flows.iter().cloned().collect();
        flows.iter().filter(|f| found(f)).map(|f| map(f)).collect()
    }

    pub fn delete(&self, id: u64) {
        self.lock()
            .flows
            .retain(|f| f.id != id || f.state == State::Paused);
    }

    pub fn clear(&self) {
        self.lock().flows.retain(|f| f.state == State::Paused);
    }

    /// Holds the flow until the user resumes it. A dropped connection releases it.
    pub async fn pause(&self, id: u64, paused: Paused) -> Edit {
        struct Release<'a>(&'a Store, u64);
        impl Drop for Release<'_> {
            fn drop(&mut self) {
                self.0.lock().resumers.remove(&self.1);
                self.0.update(self.1, |f| {
                    f.paused = None;
                    f.state = State::Pending;
                });
            }
        }
        let (sender, receiver) = oneshot::channel();
        self.lock().resumers.insert(id, sender);
        let _release = Release(self, id);
        self.update(id, |f| {
            f.state = State::Paused;
            f.paused = Some(paused);
        });
        receiver.await.unwrap_or(Edit {
            abort: true,
            ..Edit::default()
        })
    }

    pub fn resume(&self, id: u64, edit: Edit) -> bool {
        self.lock()
            .resumers
            .remove(&id)
            .is_some_and(|s| s.send(edit).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_can_be_recorded_while_a_search_runs() {
        let store = Store::default();
        store.add(Flow::default());
        // Would deadlock if the lock were held while flows are read.
        let seen = store.filter("", |_| store.add(Flow::default()));
        assert_eq!((seen.len(), store.filter("", |f| f.id).len()), (1, 2));
    }
}
