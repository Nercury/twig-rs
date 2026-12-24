//! An ordered table of named entries: a PHP array with string keys (`$this->blocks`, `$blocks`), in insertion order,
//! whose entries are found by name in constant time like PHP's hash tables.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::value::PhpString;

/// How many entries a [`NamedTable`] holds before a lookup indexes their names.
const INDEX_MIN: usize = 16;

/// Entries keyed by name in insertion order; setting an existing name replaces its value in place. A name given twice
/// to [`from_vec`](Self::from_vec) is found at its first entry.
#[derive(Clone)]
pub(crate) struct NamedTable<V> {
    entries: Vec<(PhpString, V)>,
    /// The positions of the names, made by the first lookup in a table of more than [`INDEX_MIN`] entries.
    index: OnceLock<Index>,
}

type Index = HashMap<PhpString, usize, foldhash::fast::RandomState>;

impl<V> Default for NamedTable<V> {
    fn default() -> Self {
        NamedTable {
            entries: Vec::new(),
            index: OnceLock::new(),
        }
    }
}

impl<V> NamedTable<V> {
    /// A table of `entries`, as they are.
    pub(crate) fn from_vec(entries: Vec<(PhpString, V)>) -> Self {
        NamedTable {
            entries,
            index: OnceLock::new(),
        }
    }

    fn position(&self, name: &[u8]) -> Option<usize> {
        if self.entries.len() <= INDEX_MIN {
            return self
                .entries
                .iter()
                .position(|(key, _)| key.as_bytes() == name);
        }
        let index = self.index.get_or_init(|| {
            let mut index = Index::default();
            for (position, (key, _)) in self.entries.iter().enumerate() {
                index.entry(key.clone()).or_insert(position);
            }
            index
        });
        index.get(name).copied()
    }

    /// `$table[$name] = $value`.
    pub(crate) fn set(&mut self, name: PhpString, value: V) {
        if let Some(position) = self.position(name.as_bytes()) {
            self.entries[position].1 = value;
            return;
        }
        if let Some(index) = self.index.get_mut() {
            index.insert(name.clone(), self.entries.len());
        }
        self.entries.push((name, value));
    }

    /// `$table[$name]`.
    pub(crate) fn get(&self, name: &[u8]) -> Option<&V> {
        self.position(name)
            .map(|position| &self.entries[position].1)
    }

    /// The entries in order.
    pub(crate) fn iter(&self) -> std::slice::Iter<'_, (PhpString, V)> {
        self.entries.iter()
    }

    /// Whether the table is empty.
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_entry_of_a_name() {
        for count in [3, 40] {
            let mut entries: Vec<_> = (0..count)
                .map(|i| (PhpString::from(format!("b{i}").as_str()), i))
                .collect();
            entries.push((PhpString::from("b1"), 100));
            let mut table = NamedTable::from_vec(entries);
            assert_eq!(table.get(b"b1"), Some(&1));
            table.set(PhpString::from("b1"), 200);
            assert_eq!(table.get(b"b1"), Some(&200));
            assert_eq!(table.iter().last().map(|(_, v)| *v), Some(100));
        }
    }

    #[test]
    fn keeps_the_first_position_and_the_last_value() {
        for count in [3, 40] {
            let mut table = NamedTable::default();
            for i in 0..count {
                table.set(PhpString::from(format!("b{i}").as_str()), i);
            }
            table.set(PhpString::from("b1"), 100);
            table.set(PhpString::from("new"), 200);
            assert_eq!(table.iter().len(), count + 1);
            assert_eq!(table.get(b"b1"), Some(&100));
            assert_eq!(table.get(b"b2"), Some(&2));
            assert_eq!(table.get(b"new"), Some(&200));
            assert_eq!(table.get(b"none"), None);
            let names: Vec<&[u8]> = table.iter().map(|(name, _)| name.as_bytes()).collect();
            assert_eq!(names[1], b"b1");
            assert_eq!(names[count], b"new");
        }
    }
}
