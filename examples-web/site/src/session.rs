//! An in-memory session store with flash messages and CSRF tokens: demo code, enough to show the templates' side.
//! A real app uses its framework's session crate (tower-sessions, actix-session) and a CSRF crate.
//!
//! The session cookie holds `id.signature`, where the signature is a keyed hash of the id; a cookie whose signature
//! does not match is replaced by a new session. Data is stored on the first write only, so requests that only read
//! (crawlers, `curl`) allocate nothing. CSRF tokens are keyed hashes of the session id and the token id, so they need
//! no storage either. The key is SipHash's random per-process key (`RandomState`): fine for a demo, not a vetted MAC.

use std::collections::HashMap;
use std::hash::{BuildHasher, RandomState};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// The name of the session cookie.
pub const COOKIE: &str = "sid";

/// The value of the session cookie in a `Cookie` header (`a=1; sid=value`).
pub fn cookie_value(header: &str) -> Option<&str> {
    header
        .split(';')
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

/// The sessions of the process.
pub struct Sessions {
    key: RandomState,
    counter: AtomicU64,
    data: Mutex<HashMap<String, SessionData>>,
}

#[derive(Default)]
struct SessionData {
    user: Option<String>,
    flashes: Vec<(String, String)>,
}

impl Default for Sessions {
    fn default() -> Self {
        Sessions::new()
    }
}

impl Sessions {
    /// An empty store with a fresh key.
    pub fn new() -> Sessions {
        Sessions {
            key: RandomState::new(),
            counter: AtomicU64::new(0),
            data: Mutex::new(HashMap::new()),
        }
    }

    /// The session of a cookie value, or a new session: `(id, Set-Cookie value for a new session)`.
    pub fn resolve(&self, cookie: Option<&str>) -> (String, Option<String>) {
        if let Some((id, signature)) = cookie.and_then(|cookie| cookie.split_once('.'))
            && self.sign(id) == signature
        {
            return (id.to_owned(), None);
        }
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let count = self.counter.fetch_add(1, Ordering::Relaxed);
        let id = format!(
            "{:016x}{:016x}",
            self.key.hash_one(("id", nanos, count)),
            self.key.hash_one((count, nanos))
        );
        let cookie = format!(
            "{COOKIE}={id}.{}; Path=/; HttpOnly; SameSite=Lax",
            self.sign(&id)
        );
        (id, Some(cookie))
    }

    fn sign(&self, id: &str) -> String {
        format!("{:016x}", self.key.hash_one(("session", id)))
    }

    fn with<R>(&self, id: &str, f: impl FnOnce(&mut SessionData) -> R) -> R {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        f(data.entry(id.to_owned()).or_default())
    }

    fn read<R>(&self, id: &str, f: impl FnOnce(Option<&mut SessionData>) -> R) -> R {
        let mut data = self.data.lock().unwrap_or_else(|e| e.into_inner());
        f(data.get_mut(id))
    }

    /// Adds a flash message of a type (`success`, `error`, ...).
    pub fn add_flash(&self, id: &str, kind: &str, message: String) {
        self.with(id, |session| {
            session.flashes.push((kind.to_owned(), message))
        });
    }

    /// Takes the flash messages of the given types (all with `None`), in the order they were added: reading flashes
    /// removes them, as Symfony's `app.flashes` does.
    pub fn take_flashes(&self, id: &str, types: Option<&[String]>) -> Vec<(String, String)> {
        self.read(id, |session| {
            let Some(session) = session else {
                return Vec::new();
            };
            let (taken, kept) = std::mem::take(&mut session.flashes)
                .into_iter()
                .partition(|(kind, _)| types.is_none_or(|types| types.contains(kind)));
            session.flashes = kept;
            taken
        })
    }

    /// The user name remembered by [`set_user`](Self::set_user).
    pub fn user(&self, id: &str) -> Option<String> {
        self.read(id, |session| {
            session.and_then(|session| session.user.clone())
        })
    }

    /// Remembers a user name.
    pub fn set_user(&self, id: &str, name: &str) {
        self.with(id, |session| session.user = Some(name.to_owned()));
    }

    /// The CSRF token of `token_id` for a session (Symfony's `csrf_token(token_id)`).
    pub fn csrf_token(&self, id: &str, token_id: &str) -> String {
        format!("{:016x}", self.key.hash_one(("csrf", id, token_id)))
    }

    /// Whether `token` is the session's token for `token_id`.
    pub fn is_csrf_token_valid(&self, id: &str, token_id: &str, token: &str) -> bool {
        let expected = self.csrf_token(id, token_id);
        // compare every byte, so that the time taken does not tell how much of the token matched
        expected.len() == token.len()
            && expected
                .bytes()
                .zip(token.bytes())
                .fold(0, |acc, (a, b)| acc | (a ^ b))
                == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signed_cookie_keeps_its_session_and_a_forged_one_gets_a_new_one() {
        let sessions = Sessions::new();
        let (id, cookie) = sessions.resolve(None);
        let cookie = cookie.expect("a new session sets a cookie");
        let value = cookie
            .strip_prefix("sid=")
            .and_then(|c| c.split(';').next())
            .expect("sid=value;");
        assert_eq!(sessions.resolve(Some(value)), (id.clone(), None));
        let (other, cookie) = sessions.resolve(Some(&format!("{id}.0000000000000000")));
        assert_ne!(other, id);
        assert!(cookie.is_some());
    }

    #[test]
    fn the_cookie_value_is_found_among_others() {
        assert_eq!(cookie_value("a=1; sid=abc.def; sidx=2"), Some("abc.def"));
        assert_eq!(cookie_value("sidx=2"), None);
    }

    #[test]
    fn flashes_are_taken_by_type() {
        let sessions = Sessions::new();
        sessions.add_flash("s", "success", "saved".into());
        sessions.add_flash("s", "error", "failed".into());
        assert_eq!(
            sessions.take_flashes("s", Some(&["error".into()])),
            [("error".into(), "failed".into())]
        );
        assert_eq!(
            sessions.take_flashes("s", None),
            [("success".into(), "saved".into())]
        );
        assert!(sessions.take_flashes("s", None).is_empty());
    }

    #[test]
    fn csrf_tokens_depend_on_the_session_and_the_id() {
        let sessions = Sessions::new();
        let token = sessions.csrf_token("s", "form");
        assert!(sessions.is_csrf_token_valid("s", "form", &token));
        assert!(!sessions.is_csrf_token_valid("t", "form", &token));
        assert!(!sessions.is_csrf_token_valid("s", "other", &token));
        assert!(!sessions.is_csrf_token_valid("s", "form", ""));
    }
}
