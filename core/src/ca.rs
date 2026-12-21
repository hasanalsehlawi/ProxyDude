use hudsucker::{
    certificate_authority::RcgenAuthority,
    rcgen::{
        BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose,
        date_time_ymd,
    },
    rustls::crypto::aws_lc_rs,
};
use std::{fs, io, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

/// Loads the root CA from `dir`, creating it (key readable by the owner only) on first run.
pub fn load(dir: &Path) -> io::Result<RcgenAuthority> {
    let (cert_path, key_path) = (dir.join("ca.pem"), dir.join("ca.key"));
    if !cert_path.exists() || !key_path.exists() {
        let key = KeyPair::generate().map_err(io::Error::other)?;
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params
            .distinguished_name
            .push(DnType::CommonName, "ProxyDude Root CA");
        params.not_before = date_time_ymd(2025, 1, 1);
        params.not_after = date_time_ymd(2035, 1, 1);
        let cert = params.self_signed(&key).map_err(io::Error::other)?;
        let _ = fs::remove_file(&key_path);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&key_path)?
            .write_all(key.serialize_pem().as_bytes())?;
        fs::write(&cert_path, cert.pem())?;
    }
    let key = KeyPair::from_pem(&fs::read_to_string(key_path)?).map_err(io::Error::other)?;
    let issuer =
        Issuer::from_ca_cert_pem(&fs::read_to_string(cert_path)?, key).map_err(io::Error::other)?;
    Ok(RcgenAuthority::new(
        issuer,
        1_000,
        aws_lc_rs::default_provider(),
    ))
}
