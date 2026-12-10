//! Unit tests for SQL row-lock clauses and [`LockRank`] ordering.

mod clauses {
    use super::super::super::IntoSql as _;
    use super::super::clause::holds_locking_clause;
    use super::super::{Locking, RowLock, SqlFragment};

    fn text(fragment: &SqlFragment) -> String {
        fragment.into_sql_string()
    }

    #[test]
    fn each_lock_writes_its_clause() {
        for (lock, clause) in [
            (RowLock::Update, " FOR UPDATE"),
            (RowLock::NoKeyUpdate, " FOR NO KEY UPDATE"),
            (RowLock::Share, " FOR SHARE"),
            (RowLock::KeyShare, " FOR KEY SHARE"),
        ] {
            assert_eq!(text(&Locking::from(lock).clause()), clause);
        }
        assert_eq!(
            text(&RowLock::KeyShare.of("e").clause()),
            " FOR KEY SHARE OF e"
        );
    }

    #[test]
    fn a_lock_that_skips_what_others_hold_says_so_last() {
        assert_eq!(
            text(&Locking::from(RowLock::NoKeyUpdate).skipping_clause()),
            " FOR NO KEY UPDATE SKIP LOCKED"
        );
        assert_eq!(
            text(&RowLock::Update.of("files").skipping_clause()),
            " FOR UPDATE OF files SKIP LOCKED"
        );
    }

    #[test]
    #[should_panic(expected = "invalid SQL table alias")]
    fn a_table_that_is_no_name_is_refused() {
        let _ = RowLock::Share.of("u; DROP");
    }

    #[test]
    fn a_clause_is_seen_however_a_statement_writes_it() {
        for statement in [
            "SELECT id FROM users WHERE id = $1 FOR UPDATE",
            "SELECT 1 FROM t for  no key\n update",
            "SELECT 1 FROM t FOR /* held */ SHARE",
            "SELECT 1 FROM t FOR -- held\n KEY SHARE OF t",
        ] {
            assert!(holds_locking_clause(statement), "{statement:?}");
        }
        for lock in [
            RowLock::Update,
            RowLock::NoKeyUpdate,
            RowLock::Share,
            RowLock::KeyShare,
        ] {
            assert!(holds_locking_clause(&text(&Locking::from(lock).clause())));
        }
    }

    #[test]
    fn words_that_only_look_alike_are_no_clause() {
        for statement in [
            "UPDATE users SET name = $1",
            "SELECT 1 -- waiting for updates",
            "SELECT 'for sharing'",
            "SELECT 1 FROM t WHERE a - b > 0 /* for */ AND share = 1",
            "FORUPDATE",
            "FOR KEY",
        ] {
            assert!(!holds_locking_clause(statement), "{statement:?}");
        }
    }
}

#[cfg(debug_assertions)]
mod ranks {
    use super::super::super::Sql;
    use super::super::LockRank::{
        ApiToken, Blob, Block, Container, CourseItem, DeletedContainers, Instance, Invitation,
        LinkTurn, OrgPlan, OrgStorage, Organization, PendingProvider, Provider, Session, Upload,
        Users, Workspace, WorkspaceMembers,
    };
    use super::super::{
        LockClause, LockRank, Locking, RowLock, TakenLock, check_clause, push_checked_lock,
    };

    /// A statement of `text` as the scope starts one.
    fn statement(text: &str) -> Sql {
        Sql {
            text: text.to_owned(),
            params: Vec::new(),
            invalid_id: None,
            invalid_time: None,
            changes_no_access: false,
            declared: crate::revisions::Declared::default(),
            may_lock: false,
        }
    }

    /// A statement of raw text, as a test writes one (`Scope::sql_unchecked`).
    fn raw(text: &str) -> Sql {
        Sql {
            may_lock: true,
            ..statement(text)
        }
    }

    #[test]
    #[should_panic(expected = "a locking clause that no Scope::row_lock wrote")]
    fn a_clause_put_together_from_pieces_is_caught_as_it_runs() {
        let mut sql = statement("SELECT id FROM t");
        sql.push([" FOR ", "UPDATE"]);
        check_clause(&sql);
    }

    #[test]
    fn a_clause_pushed_as_a_lock_runs() {
        let mut sql = statement("SELECT id FROM t");
        sql.push_lock(LockClause(Locking::from(RowLock::Update).clause()));
        check_clause(&sql);
        check_clause(&raw("SELECT 1 FROM t FOR UPDATE"));
        check_clause(&statement("SELECT 1 FROM t"));
    }

    #[test]
    fn the_new_ranks_take_their_places() {
        // A trial's settings before the provider; a link and a course's exam under the
        // board, before the trash; an account before its session and its token; uploads
        // before blobs and org storage counters.
        take(&[
            (Organization, "o"),
            (PendingProvider, "o"),
            (Provider, "p"),
            (Workspace, "w"),
            (Container, "c"),
            (Invitation, "i"),
            (CourseItem, "e"),
            (DeletedContainers, "w"),
            (Block, "b"),
            (WorkspaceMembers, "w:u"),
            (Users, "u"),
            (Session, "s"),
            (ApiToken, "t"),
            (OrgPlan, "o"),
            (Upload, "up"),
            (Blob, "bl"),
            (OrgStorage, "o"),
        ]);
    }

    #[test]
    fn an_erasure_holds_the_providers_of_its_organizations_before_their_links() {
        take(&[
            (Instance, "1"),
            (LinkTurn, "links"),
            (Organization, "o1"),
            (Organization, "o2"),
            (Provider, "o1"),
            (Provider, "o2"),
            (Invitation, "o1"),
            (Invitation, "o2"),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn a_provider_is_not_held_after_a_link() {
        take(&[(Provider, "o1"), (Invitation, "o1"), (Provider, "o2")]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn a_link_is_not_held_after_the_trash() {
        take(&[
            (Container, "c"),
            (DeletedContainers, "w"),
            (Invitation, "i"),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn a_session_is_not_held_before_its_account() {
        take(&[(Session, "s"), (Users, "u")]);
    }

    /// Records `sequence` in its order, as a transaction takes its locks, each as a
    /// change of its row holds it.
    fn take(sequence: &[(LockRank, &str)]) -> Vec<TakenLock> {
        let held: Vec<(LockRank, &str, RowLock)> = sequence
            .iter()
            .map(|(rank, key)| (*rank, *key, RowLock::NoKeyUpdate))
            .collect();
        take_as(&held)
    }

    /// Records `sequence` in its order, each lock as strong as it says.
    fn take_as(sequence: &[(LockRank, &str, RowLock)]) -> Vec<TakenLock> {
        let mut locks = Vec::new();
        for (rank, key, lock) in sequence {
            push_checked_lock(&mut locks, *rank, key, *lock);
        }
        locks
    }

    #[test]
    fn a_lock_is_made_stronger_while_nothing_after_it_is_held() {
        let locks = take_as(&[
            (Organization, "o", RowLock::Update),
            (Container, "a", RowLock::KeyShare),
            (Container, "a", RowLock::Share),
            (Container, "a", RowLock::NoKeyUpdate),
            (Container, "a", RowLock::Update),
            // Nothing deeper, nor a greater key, came since the first lock of the row.
            (Organization, "o", RowLock::Update),
            (Block, "b", RowLock::Update),
        ]);
        let taken: Vec<_> = locks.iter().map(TakenLock::parts).collect();
        assert_eq!(
            taken,
            [
                (Organization, "o", RowLock::Update),
                (Container, "a", RowLock::Update),
                (Block, "b", RowLock::Update),
            ]
        );
    }

    #[test]
    fn a_lock_no_stronger_is_taken_again_after_deeper_ones() {
        // As each deletion of a board holds again what its write held before.
        let locks = take_as(&[
            (Container, "a", RowLock::Update),
            (Container, "b", RowLock::Update),
            (Block, "x", RowLock::Update),
            (Container, "a", RowLock::Update),
            (Block, "x", RowLock::Update),
            (Container, "b", RowLock::NoKeyUpdate),
            (Container, "a", RowLock::KeyShare),
        ]);
        let taken: Vec<_> = locks.iter().map(TakenLock::parts).collect();
        assert_eq!(
            taken,
            [
                (Container, "a", RowLock::Update),
                (Container, "b", RowLock::Update),
                (Block, "x", RowLock::Update),
            ]
        );
    }

    #[test]
    #[should_panic(expected = "lock strength upgrade violation")]
    fn a_board_is_not_held_for_its_deletion_once_its_blocks_are() {
        take_as(&[
            (Container, "a", RowLock::NoKeyUpdate),
            (Block, "x", RowLock::Update),
            (Container, "a", RowLock::Update),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock strength upgrade violation")]
    fn a_board_is_not_held_more_strongly_once_a_later_board_is() {
        take_as(&[
            (Container, "a", RowLock::NoKeyUpdate),
            (Container, "b", RowLock::NoKeyUpdate),
            (Container, "a", RowLock::Update),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock strength upgrade violation")]
    fn a_shared_row_is_not_taken_for_a_change_after_deeper_ones() {
        take_as(&[
            (Workspace, "w", RowLock::KeyShare),
            (Container, "c", RowLock::NoKeyUpdate),
            (Workspace, "w", RowLock::Share),
        ]);
    }

    #[test]
    fn members_are_made_stronger_whatever_their_keys() {
        take_as(&[
            (WorkspaceMembers, "w:b", RowLock::Share),
            (WorkspaceMembers, "w:a", RowLock::Share),
            (WorkspaceMembers, "w:b", RowLock::Update),
        ]);
    }

    #[test]
    fn each_workspace_of_an_organization_is_a_pass_with_its_own_order() {
        // As an account leaves its workspaces: each one's boards, trash and members.
        let locks = take(&[
            (Organization, "o"),
            (Workspace, "w1"),
            (Container, "c5"),
            (Container, "c7"),
            (DeletedContainers, "w1"),
            (WorkspaceMembers, "c7"),
            (WorkspaceMembers, "c5"),
            (Workspace, "w2"),
            (Container, "c1"),
            (Block, "b1"),
            (Workspace, "w3"),
        ]);
        assert_eq!(locks.len(), 11, "nothing is forgotten: {locks:?}");
    }

    #[test]
    fn the_turn_takes_organizations_in_any_order() {
        take(&[
            (Instance, "1"),
            (LinkTurn, "links"),
            (Organization, "o2"),
            (Workspace, "w9"),
            (Container, "c9"),
            (Organization, "o1"),
            (Workspace, "w1"),
        ]);
    }

    #[test]
    #[should_panic(expected = "out-of-order Workspace pass")]
    fn workspaces_are_passed_in_the_order_of_their_keys() {
        take(&[
            (Organization, "o"),
            (Workspace, "w2"),
            (Container, "c1"),
            (Workspace, "w1"),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn a_board_is_not_taken_before_the_first_workspace() {
        take(&[(Organization, "o"), (Container, "c1"), (Workspace, "w1")]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn the_boards_of_a_pass_are_taken_in_order() {
        take(&[
            (Organization, "o"),
            (Workspace, "w1"),
            (Container, "c2"),
            (Container, "c1"),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn the_boards_of_a_later_pass_are_taken_in_order() {
        take(&[
            (Organization, "o"),
            (Workspace, "w1"),
            (Container, "c9"),
            (Workspace, "w2"),
            (Container, "c2"),
            (Container, "c1"),
        ]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn no_workspace_is_passed_without_its_organization() {
        take(&[(Workspace, "w1"), (Container, "c1"), (Workspace, "w2")]);
    }

    #[test]
    #[should_panic(expected = "lock rank violation")]
    fn no_pass_begins_once_an_account_is_held() {
        take(&[
            (Organization, "o"),
            (Workspace, "w1"),
            (Users, "u"),
            (Workspace, "w2"),
        ]);
    }
}
