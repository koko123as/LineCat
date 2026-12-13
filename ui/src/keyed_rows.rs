//! Keyed list updates (FlClash's `ConnectionRows.update`): kept rows written only when they
//! differ, gone ones removed, new ones inserted, never a `VecModel::set_vec` reset of all.

use slint::{Model, VecModel};
use std::collections::HashSet;
use std::hash::Hash;

/// Above this many inserts and removes, one reset costs less than row by row.
pub const PATCH_MAX: usize = 128;

/// Removes come first, highest index first; `Insert` and `Keep` name the new row's index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Remove(usize),
    Insert(usize),
    Keep(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Same,
    /// Changed only in what may land a few frames late (a speed, a duration).
    Minor,
    Major,
}

/// The steps that turn `old` into `new` while the rows both hold keep their order; `None`
/// when a key repeats, kept rows were reordered, or more than `max` rows come and go.
pub fn diff<K: Eq + Hash>(old: &[K], new: &[K], max: usize) -> Option<Vec<Op>> {
    let new_keys: HashSet<&K> = new.iter().collect();
    let old_keys: HashSet<&K> = old.iter().collect();
    if new_keys.len() != new.len() || old_keys.len() != old.len() {
        return None;
    }
    let mut ops: Vec<Op> = (0..old.len())
        .rev()
        .filter(|&i| !new_keys.contains(&old[i]))
        .map(Op::Remove)
        .collect();
    let mut moved = ops.len();
    if moved > max {
        return None;
    }
    let mut kept = old.iter().filter(|k| new_keys.contains(k));
    for (i, k) in new.iter().enumerate() {
        if old_keys.contains(k) {
            if kept.next() != Some(k) {
                return None;
            }
            ops.push(Op::Keep(i));
        } else {
            moved += 1;
            ops.push(Op::Insert(i));
        }
        if moved > max {
            return None;
        }
    }
    Some(ops)
}

/// Lays `rows` over `model` by `key`, writing major changes at once and returning the minor ones
/// by index; `compare` may move what the old row shares (a nested model) into the new one.
pub fn patch<T, K>(
    model: &VecModel<T>,
    rows: Vec<T>,
    key: impl Fn(&T) -> K,
    mut compare: impl FnMut(&T, &mut T) -> Change,
) -> Vec<(usize, T)>
where
    T: Clone + 'static,
    K: Eq + Hash,
{
    let old: Vec<T> = model.iter().collect();
    let old_keys: Vec<K> = old.iter().map(&key).collect();
    let new_keys: Vec<K> = rows.iter().map(&key).collect();
    let Some(ops) = diff(&old_keys, &new_keys, PATCH_MAX) else {
        model.set_vec(rows);
        return Vec::new();
    };
    let gone: HashSet<usize> = ops
        .iter()
        .filter_map(|op| match op {
            Op::Remove(i) => Some(*i),
            _ => None,
        })
        .collect();
    let mut kept = old
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !gone.contains(i))
        .map(|(_, row)| row);
    let mut rows = rows.into_iter();
    let mut minor = Vec::new();
    for op in ops {
        match op {
            Op::Remove(i) => {
                model.remove(i);
            }
            Op::Insert(i) => {
                if let Some(row) = rows.next() {
                    model.insert(i, row);
                }
            }
            Op::Keep(i) => {
                let (Some(was), Some(mut row)) = (kept.next(), rows.next()) else {
                    continue;
                };
                match compare(&was, &mut row) {
                    Change::Same => {}
                    Change::Minor => minor.push((i, row)),
                    Change::Major => model.set_row_data(i, row),
                }
            }
        }
    }
    minor
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(old: &[i32], new: &[i32]) -> Option<Vec<i32>> {
        let ops = diff(old, new, PATCH_MAX)?;
        let mut list = old.to_vec();
        for op in ops {
            match op {
                Op::Remove(i) => {
                    list.remove(i);
                }
                Op::Insert(i) => list.insert(i, new[i]),
                Op::Keep(i) => assert_eq!(list[i], new[i]),
            }
        }
        Some(list)
    }

    #[test]
    fn rows_on_top_insert_and_rows_gone_remove() {
        assert_eq!(run(&[3, 2, 1], &[5, 4, 3, 1]), Some(vec![5, 4, 3, 1]));
        assert_eq!(run(&[3, 2, 1], &[]), Some(vec![]));
        assert_eq!(run(&[], &[2, 1]), Some(vec![2, 1]));
        assert_eq!(run(&[4, 3, 2, 1], &[6, 4, 2, 0]), Some(vec![6, 4, 2, 0]));
    }

    #[test]
    fn unchanged_rows_are_only_kept() {
        let ops = diff(&[2, 1], &[2, 1], PATCH_MAX).unwrap();
        assert_eq!(ops, vec![Op::Keep(0), Op::Keep(1)]);
    }

    #[test]
    fn reordered_or_repeated_keys_give_up() {
        assert_eq!(diff(&[1, 2], &[2, 1], PATCH_MAX), None);
        assert_eq!(diff(&[1, 1], &[1], PATCH_MAX), None);
        assert_eq!(diff(&[1], &[2, 2], PATCH_MAX), None);
    }

    #[test]
    fn too_many_changes_give_up() {
        let old: Vec<i32> = (0..10).collect();
        let new: Vec<i32> = (10..20).collect();
        assert_eq!(diff(&old, &new, 19), None);
        assert!(diff(&old, &new, 20).is_some());
    }

    #[test]
    fn patch_writes_major_changes_and_returns_minor_ones() {
        let model = VecModel::from(vec![(3, "c"), (2, "b"), (1, "a")]);
        let rows = vec![(4, "d"), (3, "C"), (1, "a!")];
        let minor = patch(
            &model,
            rows,
            |r| r.0,
            |was, now| {
                if was == now {
                    Change::Same
                } else if now.1.ends_with('!') {
                    Change::Minor
                } else {
                    Change::Major
                }
            },
        );
        let shown: Vec<(i32, &str)> = model.iter().collect();
        assert_eq!(shown, vec![(4, "d"), (3, "C"), (1, "a")]);
        assert_eq!(minor, vec![(2, (1, "a!"))]);
    }

    #[test]
    fn patch_falls_back_to_a_reset() {
        let model = VecModel::from(vec![1, 2]);
        let minor = patch(&model, vec![2, 1], |r| *r, |_, _| Change::Major);
        assert!(minor.is_empty());
        assert_eq!(model.iter().collect::<Vec<_>>(), vec![2, 1]);
    }
}
