//! One desktop-owned share. Dropping it invalidates all issued capabilities.
pub mod desktop;
pub mod session;
pub mod transport;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use winc_protocol::{Credentials, Pair};

type Hash = [u8; 32];
fn digest(s: &str) -> Hash {
    Sha256::digest(s.as_bytes()).into()
}
fn secret() -> Result<String, getrandom::Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
pub fn resource_id() -> Result<String, getrandom::Error> {
    secret()
}

pub struct Share {
    pub epoch: String,
    pairing: Option<(Hash, Instant)>,
    pending: Option<(String, String, Instant)>,
    attempts: VecDeque<Instant>,
    devices: HashMap<String, Hash>,
}
impl Share {
    pub fn open() -> Result<(Self, String), getrandom::Error> {
        let mut share = Self {
            epoch: secret()?,
            pairing: None,
            pending: None,
            attempts: VecDeque::new(),
            devices: HashMap::new(),
        };
        let key = share.issue()?;
        Ok((share, key))
    }
    pub fn issue(&mut self) -> Result<String, getrandom::Error> {
        let key = secret()?;
        self.pending = None;
        self.pairing = Some((digest(&key), Instant::now() + Duration::from_secs(120)));
        Ok(key)
    }
    // Return a correlation ID to the desktop, never a bearer token to the requester.
    pub fn request(&mut self, pair: Pair, now: Instant) -> Option<String> {
        self.attempts
            .retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(60));
        if self.attempts.len() >= 5 {
            return None;
        }
        self.attempts.push_back(now);
        let (expected, deadline) = self.pairing?;
        if now >= deadline
            || pair.device.trim().is_empty()
            || pair.device.len() > 96
            || pair.device.chars().any(char::is_control)
            || !bool::from(expected.ct_eq(&digest(&pair.key)))
        {
            return None;
        }
        let id = secret().ok()?;
        self.pairing = None;
        self.pending = Some((id.clone(), pair.device, deadline));
        Some(id)
    }
    pub fn pending(&self) -> Option<(&str, &str)> {
        self.pending
            .as_ref()
            .filter(|p| p.2 > Instant::now())
            .map(|p| (p.0.as_str(), p.1.as_str()))
    }
    pub fn decide(&mut self, id: &str, approve: bool) -> Option<Credentials> {
        if self.pending.as_ref()?.0 != id {
            return None;
        }
        let (_, _, deadline) = self.pending.take()?;
        if !approve || Instant::now() >= deadline {
            return None;
        }
        let token = secret().ok()?;
        self.devices.insert(id.into(), digest(&token));
        Some(Credentials { token })
    }
    pub fn authenticate(&self, bearer: &str) -> Option<&str> {
        let actual = digest(bearer);
        self.devices
            .iter()
            .find(|(_, hash)| bool::from(hash.ct_eq(&actual)))
            .map(|(id, _)| id.as_str())
    }
    pub fn revoke(&mut self, id: &str) {
        self.devices.remove(id);
    }
    pub fn active(&self, id: &str) -> bool {
        self.devices.contains_key(id)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn pair(key: &str) -> Pair {
        Pair {
            device: "手机".into(),
            key: key.into(),
        }
    }
    #[test]
    fn single_use_and_revocation() {
        let (mut s, key) = Share::open().unwrap();
        let id = s.request(pair(&key), Instant::now()).unwrap();
        assert!(s.authenticate(&key).is_none());
        assert!(s.request(pair(&key), Instant::now()).is_none());
        assert!(s.decide("wrong", true).is_none());
        let token = s.decide(&id, true).unwrap().token;
        assert_eq!(s.authenticate(&token), Some(id.as_str()));
        assert!(s.decide(&id, true).is_none());
        s.revoke(&id);
        assert!(s.authenticate(&token).is_none());
    }
    #[test]
    fn expiration_and_rate_limit() {
        let (mut s, key) = Share::open().unwrap();
        let now = Instant::now();
        for _ in 0..5 {
            assert!(s.request(pair("bad"), now).is_none());
        }
        assert!(s.request(pair(&key), now).is_none());
        assert!(
            s.request(pair(&key), now + Duration::from_secs(120))
                .is_none()
        );
    }
}
