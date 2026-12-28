use crate::flow::{Edit, Flow, Message, Paused, State, decode_body, now};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, MutexGuard},
};
use tokio::sync::oneshot;

const MAX_FLOWS: usize = 1000;
const MAX_MESSAGES: usize = 1000;
pub const DEFAULT_LIMIT_MB: u64 = 1024;

/// Memory a captured request holds in bodies and messages; opened files do not count.
fn weight(f: &Flow) -> usize {
    if !f.origin.is_empty() {
        return 0;
    }
    f.req_body.len() + f.res_body.len() + f.messages.iter().map(|m| m.text.len()).sum::<usize>()
}

#[derive(Default)]
struct Inner {
    /// Shared so that a search can read a snapshot without holding the lock.
    flows: VecDeque<Arc<Flow>>,
    resumers: HashMap<u64, oneshot::Sender<Edit>>,
    next_id: u64,
    /// Sum of `weight` over `flows`.
    bytes: usize,
    /// Set by the user; `None` is `DEFAULT_LIMIT_MB`.
    limit: Option<usize>,
}

impl Inner {
    fn limit(&self) -> usize {
        self.limit.unwrap_or((DEFAULT_LIMIT_MB as usize) << 20)
    }

    fn remove(&mut self, i: usize) {
        if let Some(f) = self.flows.remove(i) {
            self.bytes -= weight(&f);
        }
    }

    /// Drops the oldest captured requests until the rest fit; `keep` is the one being written.
    fn trim(&mut self, keep: u64) {
        while self.bytes > self.limit() {
            let oldest = self
                .flows
                .iter()
                .position(|f| f.id != keep && f.state != State::Paused && weight(f) > 0);
            let Some(oldest) = oldest else { break };
            self.remove(oldest);
        }
    }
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
                inner.remove(oldest);
            }
        }
        let id = flow.id;
        inner.bytes += weight(&flow);
        inner.flows.push_back(Arc::new(flow));
        inner.trim(id);
        id
    }

    pub fn update(&self, id: u64, change: impl FnOnce(&mut Flow)) {
        let mut inner = self.lock();
        if let Ok(i) = inner.flows.binary_search_by_key(&id, |f| f.id) {
            let flow = Arc::make_mut(&mut inner.flows[i]);
            let before = weight(flow);
            change(flow);
            let after = weight(flow);
            inner.bytes = inner.bytes - before + after;
            inner.trim(id);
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
        let limit = self.lock().limit();
        self.update(id, |f| {
            // One busy socket must not outgrow the whole limit.
            if f.messages.len() < MAX_MESSAGES && weight(f) < limit {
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
        let mut inner = self.lock();
        inner.flows.retain(|f| f.id != id || f.state == State::Paused);
        inner.bytes = inner.flows.iter().map(|f| weight(f)).sum();
    }

    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.flows.retain(|f| f.state == State::Paused);
        inner.bytes = inner.flows.iter().map(|f| weight(f)).sum();
    }

    pub fn set_limit(&self, megabytes: u64) {
        let mut inner = self.lock();
        inner.limit = Some(usize::try_from(megabytes.saturating_mul(1 << 20)).unwrap_or(usize::MAX));
        inner.trim(0);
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
    fn the_memory_limit_drops_the_oldest_captures_only() {
        let store = Store::default();
        let flow = |origin: &str| Flow { res_body: vec![0; 600 << 10], origin: origin.into(), ..Flow::default() };
        store.set_limit(1);
        let opened = store.add(flow("a.har"));
        let first = store.add(flow(""));
        let second = store.add(flow(""));
        assert_eq!(store.filter("", |f| f.id), [opened, second]);
        assert!(store.get(first).is_none());
        // Growth after the fact counts too.
        let third = store.add(Flow::default());
        store.update(third, |f| f.res_body = vec![0; 600 << 10]);
        assert_eq!(store.filter("", |f| f.id), [opened, third]);
    }

    #[test]
    fn traffic_can_be_recorded_while_a_search_runs() {
        let store = Store::default();
        store.add(Flow::default());
        // Would deadlock if the lock were held while flows are read.
        let seen = store.filter("", |_| store.add(Flow::default()));
        assert_eq!((seen.len(), store.filter("", |f| f.id).len()), (1, 2));
    }
}
