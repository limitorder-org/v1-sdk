//! History coverage (ALGORITHMS.md 1.5; STATE.md 8.6): a number that sums history rows over a window `(t1, t2]` is
//! covered when `t1 ≥ history_from_time`, or when the history starts at the book's start block. An uncovered number is
//! not computed: it is null with the reason `history_incomplete`, never a partial sum.

/// A deployment's history coverage (SCHEMA.md 2.1; API.md 1.3 `historyFrom`, `historyComplete`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coverage {
    /// History rows exist from this block on.
    pub history_from_block: u64,
    /// That block's history starts after this time (an import's block time; STATE.md 8.3 step 5).
    pub history_from_time: u64,
    /// The book's start block.
    pub start_block: u64,
}

impl Coverage {
    /// Whether a window `(t1, t2]` is covered (ALGORITHMS.md 1.5).
    pub fn covers_from(&self, t1: u64) -> bool {
        self.history_from_block == self.start_block || t1 >= self.history_from_time
    }
}

/// Why a number over history is null (ALGORITHMS.md 1.5; API.md 6.4 `uncoveredReason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uncovered {
    /// Its window starts before the deployment's history does.
    HistoryIncomplete,
}

#[cfg(test)]
mod tests {
    // Inline: a `coverage/` directory is ignored by the repository's .gitignore.
    use super::Coverage;

    /// Spec: ALGORITHMS 1.5 (covered when `t1 ≥ history_from_time`, or when `history_from_block` is the book's start
    /// block, whatever the time)
    #[test]
    fn a_window_is_covered_from_the_historys_time_or_from_the_books_start() {
        let imported = Coverage {
            history_from_block: 200,
            history_from_time: 1_000,
            start_block: 100,
        };
        assert!(imported.covers_from(1_000));
        assert!(imported.covers_from(1_001));
        assert!(!imported.covers_from(999));
        let complete = Coverage {
            history_from_block: 100,
            history_from_time: 5_000,
            start_block: 100,
        };
        assert!(complete.covers_from(10));
    }
}
