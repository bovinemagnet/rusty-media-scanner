//! A batch: barcodes scanned one after another, to be checked and saved later. The rules are
//! MyMediaScanner's `BatchEditorNotifier`, except that several matches wait for the user.

use crate::barcode;
use crate::lookup::Answer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// It can be saved as it is.
    Confirmed,
    /// The user has to choose from several.
    Conflict,
    /// Nobody knows it, or nobody was asked yet.
    NotFound,
    /// The library has it, or it is in the batch already.
    Duplicate,
    Saved,
}

impl Status {
    /// Any other text reads as [`Self::NotFound`], as in MyMediaScanner.
    pub fn from_stored(stored: &str) -> Self {
        match stored {
            "confirmed" => Self::Confirmed,
            "conflict" => Self::Conflict,
            "duplicate" => Self::Duplicate,
            "saved" => Self::Saved,
            _ => Self::NotFound,
        }
    }

    /// As MyMediaScanner stores it (`BatchItemStatus.name`).
    pub fn name(self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Conflict => "conflict",
            Self::NotFound => "notFound",
            Self::Duplicate => "duplicate",
            Self::Saved => "saved",
        }
    }

    /// What an answer makes of an item. MyMediaScanner takes the first of several by itself; whether
    /// to do so here is the owner's to decide (record 0006, question 4).
    pub fn of(answer: &Answer) -> Self {
        match answer {
            Answer::Nothing => Self::NotFound,
            Answer::One(_) => Self::Confirmed,
            Answer::Several(_) => Self::Conflict,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub barcode: String,
    /// As stored: other writers have names of their own.
    pub barcode_type: String,
    /// Unix time in milliseconds.
    pub scanned_at: i64,
    pub status: Status,
    /// What will be saved, as the JSON that is stored. It is kept as text, so that what this app doesn't
    /// know in it is never lost.
    pub metadata: Option<String>,
    /// What the service answered, in the same way.
    pub result: Option<String>,
}

/// The items in the order they were scanned, and what can be undone. That isn't stored, as in
/// MyMediaScanner.
#[derive(Debug, Default)]
pub struct Queue {
    items: Vec<Item>,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

/// One thing that the user did to one item: the item as it was on the other side of it, and its place, or
/// `None` if it wasn't there.
#[derive(Debug)]
struct Step {
    id: String,
    other: Option<(usize, Item)>,
}

impl Queue {
    pub fn new(items: Vec<Item>) -> Self {
        Self {
            items,
            ..Default::default()
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// Whether the batch has this barcode, to be saved yet.
    pub fn has(&self, barcode: &str) -> bool {
        let mut waiting = self.items.iter().filter(|i| i.status != Status::Saved);
        waiting.any(|item| barcode::is_same(&item.barcode, barcode))
    }

    pub fn add(&mut self, item: Item) {
        self.did(item.id.clone(), None);
        self.items.push(item);
    }

    /// Returns false if there is no such item, as the others do.
    pub fn remove(&mut self, id: &str) -> bool {
        let Some(place) = self.place(id) else {
            return false;
        };
        let item = self.items.remove(place);
        self.did(id.into(), Some((place, item)));
        true
    }

    /// Puts an item that the user changed in the place of the one with its ID.
    pub fn change(&mut self, item: Item) -> bool {
        let Some(place) = self.place(&item.id) else {
            return false;
        };
        let id = item.id.clone();
        let before = std::mem::replace(&mut self.items[place], item);
        self.did(id, Some((place, before)));
        true
    }

    /// Like [`Self::change`], for what a service answered. The user didn't do that, so it can't be undone.
    pub fn answer(&mut self, item: Item) -> bool {
        let place = self.place(&item.id);
        if let Some(place) = place {
            self.items[place] = item;
        }
        place.is_some()
    }

    /// The library has it now. No step may take that back, so the ones about it are forgotten.
    pub fn saved(&mut self, id: &str) -> bool {
        let place = self.place(id);
        if let Some(place) = place {
            self.items[place].status = Status::Saved;
            self.undo.retain(|step| step.id != id);
            self.redo.retain(|step| step.id != id);
        }
        place.is_some()
    }

    /// Whether there was something, and all of it is saved.
    pub fn is_done(&self) -> bool {
        !self.items.is_empty() && self.items.iter().all(|i| i.status == Status::Saved)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(step) = self.undo.pop() else {
            return false;
        };
        let step = self.swap(step);
        self.redo.push(step);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(step) = self.redo.pop() else {
            return false;
        };
        let step = self.swap(step);
        self.undo.push(step);
        true
    }

    /// Goes to the other side of a step. What is there now, with any answer that came since, is then the
    /// other side.
    fn swap(&mut self, step: Step) -> Step {
        let now = self
            .place(&step.id)
            .map(|place| (place, self.items.remove(place)));
        if let Some((place, item)) = step.other {
            self.items.insert(place.min(self.items.len()), item);
        }
        Step {
            id: step.id,
            other: now,
        }
    }

    fn did(&mut self, id: String, other: Option<(usize, Item)>) {
        self.undo.push(Step { id, other });
        self.redo.clear();
    }

    fn place(&self, id: &str) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lookup::Candidate;

    fn item(id: &str, barcode: &str, status: Status) -> Item {
        Item {
            id: id.into(),
            barcode: barcode.into(),
            barcode_type: "ean13".into(),
            scanned_at: 1,
            status,
            metadata: None,
            result: None,
        }
    }

    fn ids(queue: &Queue) -> String {
        queue.items().iter().map(|item| &*item.id).collect()
    }

    /// `a`, `b` and `c`, as they were when the app was opened.
    fn three() -> Queue {
        Queue::new(
            ["a", "b", "c"]
                .map(|id| item(id, id, Status::NotFound))
                .into(),
        )
    }

    #[test]
    fn the_statuses_are_mymediascanners() {
        for (status, name) in [
            (Status::Confirmed, "confirmed"),
            (Status::Conflict, "conflict"),
            (Status::NotFound, "notFound"),
            (Status::Duplicate, "duplicate"),
            (Status::Saved, "saved"),
        ] {
            assert_eq!(status.name(), name);
            assert_eq!(Status::from_stored(name), status);
        }
        assert_eq!(Status::from_stored("of a later version"), Status::NotFound);
    }

    #[test]
    fn several_matches_wait_for_the_user() {
        assert_eq!(Status::of(&Answer::Nothing), Status::NotFound);
        let several = Answer::Several(vec![Candidate::default(), Candidate::default()]);
        assert_eq!(Status::of(&several), Status::Conflict);
    }

    #[test]
    fn a_barcode_is_there_already_unless_it_was_saved() {
        let queue = Queue::new(vec![
            item("a", "012345678905", Status::NotFound),
            item("b", "5012345678900", Status::Saved),
            item("c", "080442957x", Status::Duplicate),
        ]);
        assert!(queue.has("12345678905"));
        assert!(queue.has("0012345678905"));
        assert!(queue.has("080442957X"));
        assert!(!queue.has("5012345678900"), "a second copy can be queued");
        assert!(!queue.has("5012345678917"));
    }

    #[test]
    fn a_removed_item_comes_back_to_its_place() {
        let mut queue = three();
        assert!(!queue.can_undo() && !queue.undo());
        assert!(!queue.remove("x"));
        assert!(!queue.can_undo(), "nothing was removed");
        assert!(queue.remove("b"));
        assert_eq!(ids(&queue), "ac");
        assert!(queue.undo());
        assert_eq!(ids(&queue), "abc");
        assert!(!queue.can_undo() && queue.can_redo());
        assert!(queue.redo());
        assert_eq!(ids(&queue), "ac");
        assert!(!queue.can_redo() && !queue.redo());
        // The first and the last, undone in turn.
        let mut queue = three();
        queue.remove("a");
        queue.remove("c");
        queue.undo();
        assert_eq!(ids(&queue), "bc");
        queue.undo();
        assert_eq!(ids(&queue), "abc");
    }

    #[test]
    fn an_answer_is_no_step_and_is_not_lost_by_one() {
        let mut queue = three();
        queue.add(item("d", "d", Status::NotFound));
        assert!(queue.answer(item("d", "d", Status::Confirmed)));
        assert!(queue.undo());
        assert_eq!(ids(&queue), "abc");
        assert!(!queue.can_undo(), "the answer was not a step");
        assert!(
            !queue.answer(item("d", "d", Status::Conflict)),
            "nobody waits for it"
        );
        assert!(queue.redo());
        assert_eq!(ids(&queue), "abcd");
        assert_eq!(queue.items()[3].status, Status::Confirmed);
    }

    #[test]
    fn a_change_is_undone_and_done_again() {
        let mut queue = three();
        assert!(queue.change(item("b", "b", Status::Confirmed)));
        assert!(!queue.change(item("x", "x", Status::Confirmed)));
        assert_eq!(queue.items()[1].status, Status::Confirmed);
        queue.undo();
        assert_eq!(queue.items()[1].status, Status::NotFound);
        queue.redo();
        assert_eq!(queue.items()[1].status, Status::Confirmed);
        // A new step ends what could be done again.
        queue.undo();
        queue.remove("a");
        assert!(!queue.can_redo());
        assert_eq!(ids(&queue), "bc");
    }

    #[test]
    fn what_was_saved_stays_saved_whatever_is_undone() {
        let mut queue = three();
        queue.change(item("a", "a", Status::Confirmed));
        queue.change(item("b", "b", Status::Confirmed));
        queue.remove("c");
        queue.undo();
        assert!(queue.saved("a"));
        assert!(!queue.saved("x"));
        assert!(queue.can_redo(), "the steps of the others stay");
        queue.undo();
        assert_eq!(queue.items()[1].status, Status::NotFound);
        assert!(!queue.can_undo(), "the only step left was of the saved one");
        while queue.redo() {}
        let now: Vec<_> = queue.items().iter().map(|i| (&*i.id, i.status)).collect();
        assert_eq!(now, [("a", Status::Saved), ("b", Status::Confirmed)]);
        // Nor by doing again what was undone before it was saved.
        queue.remove("b");
        queue.undo();
        queue.saved("b");
        assert!(!queue.redo());
        assert!(queue.is_done());
        assert_eq!(queue.items().len(), 2);
    }

    #[test]
    fn a_batch_is_done_when_all_of_it_is_saved() {
        assert!(!Queue::default().is_done(), "nothing was in it");
        let mut queue = three();
        for id in ["a", "b", "c"] {
            assert!(!queue.is_done());
            queue.saved(id);
        }
        assert!(queue.is_done());
    }
}
