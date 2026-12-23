//! Local key + CSR generation.
//!
//! ARCA does not issue certificates programmatically for the native web
//! services: you generate a private key and a Certificate Signing Request
//! locally, upload the CSR to the ARCA portal ("Administración de Certificados
//! Digitales"), and download the signed X.509 certificate. This module
//! produces the key + CSR pair, and reads the certificate ARCA issues.

use openssl::hash::MessageDigest;
use openssl::pkey::{PKey, Private};
use openssl::rsa::Rsa;
use openssl::x509::{X509, X509NameBuilder, X509ReqBuilder};

use crate::error::{Error, Result};

/// A freshly generated private key and matching CSR, both PEM-encoded.
pub struct KeyAndCsr {
    /// PKCS#8 PEM private key. Keep this secret — it is not sent to ARCA.
    pub private_key_pem: String,
    /// PEM `CERTIFICATE REQUEST` to upload to the ARCA portal.
    pub csr_pem: String,
}

/// Generate a 2048-bit RSA key and a CSR whose subject encodes the issuer's
/// CUIT and legal name, as ARCA expects:
///
/// `/C=AR/O=<razon_social>/CN=<alias>/serialNumber=CUIT <cuit>`
pub fn generate_key_and_csr(cuit: u64, razon_social: &str, alias: &str) -> Result<KeyAndCsr> {
    // 1. RSA private key.
    let rsa = Rsa::generate(2048)?;
    let pkey: PKey<Private> = PKey::from_rsa(rsa)?;

    // 2. Subject name.
    let mut name = X509NameBuilder::new()?;
    name.append_entry_by_text("C", "AR")?;
    name.append_entry_by_text("O", razon_social)?;
    name.append_entry_by_text("CN", alias)?;
    name.append_entry_by_text("serialNumber", &format!("CUIT {cuit}"))?;
    let name = name.build();

    // 3. CSR signed with the private key over SHA-256.
    let mut req = X509ReqBuilder::new()?;
    req.set_subject_name(&name)?;
    req.set_pubkey(&pkey)?;
    req.sign(&pkey, MessageDigest::sha256())?;
    let req = req.build();

    Ok(KeyAndCsr {
        private_key_pem: String::from_utf8(pkey.private_key_to_pem_pkcs8()?)
            .expect("PEM is valid UTF-8"),
        csr_pem: String::from_utf8(req.to_pem()?).expect("PEM is valid UTF-8"),
    })
}

/// What a PEM certificate says about itself.
#[derive(Debug, Clone)]
pub struct CertificateInfo {
    /// The subject's common name: the alias the CSR was made with.
    pub alias: String,
    /// When the certificate stops working, e.g. `Mar 30 12:00:00 2028 GMT`.
    pub not_after: String,
}

/// Parse a PEM certificate, e.g. to check one before saving it.
pub fn certificate_info(pem: &[u8]) -> Result<CertificateInfo> {
    let cert = X509::from_pem(pem)
        .map_err(|_| Error::Config("not a PEM certificate (-----BEGIN CERTIFICATE-----)".into()))?;
    let alias = cert
        .subject_name()
        .entries_by_nid(openssl::nid::Nid::COMMONNAME)
        .next()
        .and_then(|e| e.data().to_string().ok())
        .unwrap_or_default();
    Ok(CertificateInfo {
        alias,
        not_after: cert.not_after().to_string(),
    })
}

/// Whether `cert_pem` was issued for the private key `key_pem`.
pub fn certificate_matches_key(cert_pem: &[u8], key_pem: &[u8]) -> Result<bool> {
    let cert = X509::from_pem(cert_pem)?;
    let key = PKey::private_key_from_pem(key_pem)?;
    Ok(cert.public_key()?.public_eq(&key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openssl::nid::Nid;
    use openssl::x509::X509Req;

    #[test]
    fn csr_subject_carries_alias_cuit_and_razon_social() {
        let out = generate_key_and_csr(20111111112, "Mi Nombre", "renovado").unwrap();
        let req = X509Req::from_pem(out.csr_pem.as_bytes()).unwrap();
        let entry = |nid| {
            req.subject_name()
                .entries_by_nid(nid)
                .next()
                .unwrap()
                .data()
                .to_string()
                .unwrap()
        };
        assert_eq!(entry(Nid::COMMONNAME), "renovado");
        assert_eq!(entry(Nid::ORGANIZATIONNAME), "Mi Nombre");
        assert_eq!(entry(Nid::SERIALNUMBER), "CUIT 20111111112");
        assert!(req.verify(&req.public_key().unwrap()).unwrap());
    }

    fn self_signed(key_pem: &str) -> String {
        use openssl::asn1::Asn1Time;
        let pkey = PKey::private_key_from_pem(key_pem.as_bytes()).unwrap();
        let mut name = X509NameBuilder::new().unwrap();
        name.append_entry_by_text("CN", "invoicy-server").unwrap();
        let name = name.build();
        let mut cert = openssl::x509::X509Builder::new().unwrap();
        cert.set_subject_name(&name).unwrap();
        cert.set_issuer_name(&name).unwrap();
        cert.set_pubkey(&pkey).unwrap();
        cert.set_not_before(&Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        cert.set_not_after(&Asn1Time::days_from_now(730).unwrap())
            .unwrap();
        cert.sign(&pkey, MessageDigest::sha256()).unwrap();
        String::from_utf8(cert.build().to_pem().unwrap()).unwrap()
    }

    #[test]
    fn certificate_info_and_key_match() {
        let out = generate_key_and_csr(20111111112, "Mi Nombre", "invoicy-server").unwrap();
        let cert = self_signed(&out.private_key_pem);
        let info = certificate_info(cert.as_bytes()).unwrap();
        assert_eq!(info.alias, "invoicy-server");
        assert!(info.not_after.ends_with("GMT"), "{}", info.not_after);

        let key = out.private_key_pem.as_bytes();
        assert!(certificate_matches_key(cert.as_bytes(), key).unwrap());
        let other = generate_key_and_csr(20111111112, "Mi Nombre", "x").unwrap();
        assert!(
            !certificate_matches_key(cert.as_bytes(), other.private_key_pem.as_bytes()).unwrap()
        );

        assert!(certificate_info(b"not a cert").is_err());
    }
}
