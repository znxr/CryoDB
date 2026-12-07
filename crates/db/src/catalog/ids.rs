use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use domain::ObjectId;

pub(crate) const SEPARATOR: char = '\u{1f}';

#[derive(Default, Debug)]
pub(crate) struct IdTable {
    ids: HashMap<Box<str>, u32>,
    next: u32,
}

impl IdTable {
    pub(crate) fn id(&mut self, path: &str) -> ObjectId {
        if let Some(id) = self.ids.get(path) {
            return ObjectId(*id);
        }
        self.next += 1;
        self.ids.insert(path.into(), self.next);
        ObjectId(self.next)
    }
}

#[derive(Default, Debug)]
pub(crate) struct IdAllocator(Mutex<IdTable>);

impl IdAllocator {
    pub(crate) fn lock(&self) -> MutexGuard<'_, IdTable> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_stable_per_path_and_start_at_one() {
        let allocator = IdAllocator::default();
        let mut table = allocator.lock();
        let users = table.id("db\u{1f}users");
        let orders = table.id("db\u{1f}orders");
        assert_eq!(users, ObjectId(1));
        assert_eq!(orders, ObjectId(2));
        assert_eq!(table.id("db\u{1f}users"), users);
        assert_eq!(table.ids.len(), 2);
    }
}
