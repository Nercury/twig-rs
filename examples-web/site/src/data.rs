//! The data of the demo: a fixed catalogue of items and an in-memory guestbook, passed to templates with serde
//! (`twig::to_value`).

use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use twig::{Array, context};

/// An item of the catalogue.
#[derive(Debug, Clone, Serialize)]
pub struct Item {
    /// The id in `/items/{id}`.
    pub id: u32,
    /// The name.
    pub name: &'static str,
    /// One line about it.
    pub summary: &'static str,
    /// The price in euros.
    pub price: f64,
    /// Tags.
    pub tags: &'static [&'static str],
}

const ITEMS: &[Item] = &[
    Item {
        id: 1,
        name: "Teapot",
        summary: "Short and stout, answers 418.",
        price: 24.5,
        tags: &["kitchen", "http"],
    },
    Item {
        id: 2,
        name: "Lamp",
        summary: "Reads well, & lights <b>tags</b> literally.",
        price: 39.0,
        tags: &["home"],
    },
    Item {
        id: 3,
        name: "Notebook",
        summary: "Dotted pages for template sketches.",
        price: 7.25,
        tags: &["office"],
    },
    Item {
        id: 4,
        name: "Kettle",
        summary: "Boils water for the teapot.",
        price: 31.9,
        tags: &["kitchen"],
    },
];

/// The items whose name or summary contains `query` (case-insensitively); all for an empty query.
pub fn items(query: &str) -> Vec<Item> {
    let query = query.trim().to_lowercase();
    ITEMS
        .iter()
        .filter(|item| {
            query.is_empty()
                || item.name.to_lowercase().contains(&query)
                || item.summary.to_lowercase().contains(&query)
        })
        .cloned()
        .collect()
}

/// The item with an id.
pub fn item(id: u32) -> Option<Item> {
    ITEMS.iter().find(|item| item.id == id).cloned()
}

/// A guestbook entry.
#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    /// Its number, from 1.
    pub id: usize,
    /// Who wrote it.
    pub name: String,
    /// The message (plain text: templates escape it).
    pub message: String,
    /// Unix time.
    pub created: i64,
}

/// The guestbook: entries in memory, newest first.
#[derive(Default)]
pub struct Guestbook {
    entries: Mutex<Vec<Entry>>,
}

impl Guestbook {
    /// Adds an entry.
    pub fn add(&self, name: &str, message: &str) -> Entry {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let created = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()) as i64;
        let entry = Entry {
            id: entries.len() + 1,
            name: name.to_owned(),
            message: message.to_owned(),
            created,
        };
        entries.insert(0, entry.clone());
        entry
    }

    /// The entries, newest first.
    pub fn entries(&self) -> Vec<Entry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

/// The guestbook form as posted (`application/x-www-form-urlencoded`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct GuestbookForm {
    /// The CSRF token of `csrf_token('guestbook')`.
    #[serde(default, rename = "_token")]
    pub token: String,
    /// The name field.
    #[serde(default)]
    pub name: String,
    /// The message field.
    #[serde(default)]
    pub message: String,
}

/// The CSRF token id of the guestbook form.
pub const GUESTBOOK_TOKEN_ID: &str = "guestbook";

impl GuestbookForm {
    /// The errors by field name (`_token` for the CSRF token), empty when the form is valid. Messages are
    /// translation ids for the `trans` filter.
    pub fn validate(&self, csrf_valid: bool) -> Array {
        let mut errors = Array::new();
        if !csrf_valid {
            errors.insert("_token", "form.csrf_invalid");
        }
        if self.name.trim().is_empty() {
            errors.insert("name", "form.required");
        } else if self.name.chars().count() > 40 {
            errors.insert("name", "form.too_long");
        }
        if self.message.trim().is_empty() {
            errors.insert("message", "form.required");
        }
        errors
    }

    /// The form's values for the template.
    pub fn values(&self) -> Array {
        context! { name => self.name.as_str(), message => self.message.as_str() }
    }
}
