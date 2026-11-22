//! Refreshing a list without rebuilding it.
//!
//! A new `VecModel` makes Slint throw away and rebuild every row, so a row or
//! field that holds the keyboard loses it: every 30 seconds on the clock's
//! refresh, and on every tick of a review list. `keep` updates the list the
//! window already has, so rows that didn't change aren't touched.

use slint::{Model, ModelRc, VecModel};

/// `items` as a model: the one in `old` brought up to date when it's ours,
/// or else a new one.
pub fn keep<T: Clone + PartialEq + 'static>(old: &ModelRc<T>, items: Vec<T>) -> ModelRc<T> {
    let Some(list) = old.as_any().downcast_ref::<VecModel<T>>() else {
        return ModelRc::new(VecModel::from(items));
    };
    let count = items.len();
    for (i, item) in items.into_iter().enumerate() {
        match list.row_data(i) {
            Some(have) if have == item => {}
            Some(_) => list.set_row_data(i, item),
            None => list.push(item),
        }
    }
    while list.row_count() > count {
        list.remove(list.row_count() - 1);
    }
    old.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn texts(m: &ModelRc<String>) -> Vec<String> {
        m.iter().collect()
    }
    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn the_same_list_is_kept_and_brought_up_to_date() {
        let old = ModelRc::new(VecModel::from(words(&["a", "b", "c"])));
        let grown = keep(&old, words(&["a", "x", "c", "d"]));
        assert_eq!(texts(&grown), ["a", "x", "c", "d"]);
        // Slint compares models by identity: the same one, so no row is rebuilt.
        assert!(grown == old);
        let shrunk = keep(&old, words(&["a"]));
        assert_eq!(texts(&shrunk), ["a"]);
        assert!(shrunk == old);
    }

    #[test]
    fn a_list_that_is_not_ours_is_replaced() {
        let empty: ModelRc<String> = ModelRc::default();
        let made = keep(&empty, words(&["a"]));
        assert_eq!(texts(&made), ["a"]);
        let foreign = ModelRc::from(
            Rc::new(slint::MapModel::new(VecModel::from(vec![1, 2]), |n: i32| {
                n.to_string()
            })) as Rc<dyn Model<Data = String>>,
        );
        let replaced = keep(&foreign, words(&["z"]));
        assert_eq!(texts(&replaced), ["z"]);
        assert!(replaced != foreign);
    }
}
