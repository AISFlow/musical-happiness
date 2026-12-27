//! Card hierarchy rules in the store: depth limit 3, cycle detection, parent validity,
//! template card constraints, trash/restore/purge cascades, and duplication remapping.

use std::collections::HashMap;
use std::ops::Deref;

use fvoci_model::{
    Block, BlockError, BlockPatch, BlockType, Body, CardPropertyDefinition, ContainerPatch,
    DuplicateAs, MAX_CARD_DEPTH, PropertyType, Subscription, new_id,
};
use fvoci_store::{CopyChanges, CopyTitles, StoreError};
use serde_json::{Value, json};

use crate::common::{self, TestStore};
use crate::rows::{blocks_of, new_block};

const TOO_DEEP: BlockError = BlockError::CardTooDeep {
    limit: MAX_CARD_DEPTH,
};

/// A board of a user, whose cards go below one another.
struct Tree {
    test: TestStore,
    user: String,
    ws: String,
    board: String,
}

impl Deref for Tree {
    type Target = TestStore;

    fn deref(&self) -> &TestStore {
        &self.test
    }
}

impl Tree {
    async fn start() -> Self {
        let test = common::setup().await;
        let user = common::user(&test, "hier-user").await;
        let ws = common::workspace_of(&test, &[&user]).await;
        let boards = common::create_test_boards(&test, &ws, &user, 1).await;
        let board = boards[0].id.clone();
        Self {
            test,
            user,
            ws,
            board,
        }
    }

    /// A block of the board that is not stored yet.
    fn unsaved(&self, parent_id: &str, block_type: BlockType, title: &str) -> Block {
        Block {
            title: title.to_owned(),
            ..new_block(&self.board, parent_id, block_type)
        }
    }

    fn new_card(&self, parent_id: &str, title: &str) -> Block {
        self.unsaved(parent_id, BlockType::Card, title)
    }

    fn new_template(&self, parent_id: &str, title: &str) -> Block {
        let mut card = self.new_card(parent_id, title);
        card.fields.insert("isTemplate".to_owned(), json!(true));
        card
    }

    async fn save(&self, mut block: Block) -> Block {
        let saved = self.insert_block(&mut block, &self.user).await;
        saved.expect("block stored");
        block
    }

    async fn below(&self, parent: &Block, block_type: BlockType, title: &str) -> Block {
        self.save(self.unsaved(&parent.id, block_type, title)).await
    }

    async fn root(&self, title: &str) -> Block {
        self.save(self.new_card("", title)).await
    }

    async fn card(&self, parent: &Block, title: &str) -> Block {
        self.below(parent, BlockType::Card, title).await
    }

    /// Asserts that none of the blocks is stored, for this reason.
    async fn refuses(&self, blocks: &mut [Block], expected: &BlockError) {
        let refused = if let [block] = &mut *blocks {
            self.insert_block(block, &self.user).await
        } else {
            self.insert_blocks(blocks, &self.user).await
        };
        is_invalid(refused, expected);
        for block in blocks {
            let is_stored = self.get_block(&block.id).await.is_ok();
            assert!(!is_stored, "{} is stored: {expected:?}", block.title);
        }
    }

    async fn patch(&self, block: &Block, patch: &BlockPatch) -> Result<(), StoreError> {
        let patched = self.patch_block(&block.id, patch, &self.user).await;
        patched.map(drop)
    }

    /// Moves the card below the parent of this identifier, or to the top below none.
    async fn put_below(&self, card: &Block, parent_id: &str) -> Result<(), StoreError> {
        let below = BlockPatch {
            parent_id: Some(parent_id.to_owned()),
            ..BlockPatch::default()
        };
        self.patch(card, &below).await
    }

    async fn moved(&self, card: &Block, parent_id: &str) {
        let moved = self.put_below(card, parent_id).await;
        moved.expect("the card is moved");
    }

    async fn make_template(&self, card: &Block) -> Result<(), StoreError> {
        self.patch(card, &setting(json!({ "isTemplate": true })))
            .await
    }

    /// Asserts that each block is below the parent of the identifier beside it.
    async fn has_parents(&self, blocks: &[(&Block, &str)]) {
        for (block, parent_id) in blocks {
            let stored = self.get_block(&block.id).await.expect("it is stored");
            assert_eq!(stored.parent_id, *parent_id, "{}", block.title);
        }
    }

    async fn trash(&self, block: &Block) {
        let trashed = self.delete_block(&block.id, &self.user).await;
        trashed.expect("trashed");
    }

    /// Asserts that the block in the trash does not come back, for this reason.
    async fn stays_in_the_trash(&self, block: &Block, expected: &BlockError) {
        match self.undelete_block(&block.id, &self.user).await {
            Err(StoreError::NotRestorable { source, .. }) => {
                assert_eq!(source, *expected, "why {} is not restored", block.title);
            }
            other => panic!("not restorable for {expected:?}: {other:?}"),
        }
    }

    async fn subscribe(&self, card: &Block) {
        let subscribed = self.create_subscription(Subscription {
            block_type: BlockType::Card,
            block_id: card.id.clone(),
            user_id: self.user.clone(),
            notified_at: 0,
            created_at: 0,
            deleted_at: None,
        });
        subscribed.await.expect("subscribed");
    }

    async fn is_subscribed(&self, card: &Block) -> bool {
        let subscriptions = self.get_subscriptions(&self.user).await;
        let subscriptions = subscriptions.expect("the subscriptions are read");
        subscriptions.iter().any(|of| of.block_id == card.id)
    }

    async fn duplicate(&self, card: &Block, duplicate_as: DuplicateAs) -> Vec<Block> {
        let copied = common::duplicate_card(self, &self.board, &card.id, &self.user, duplicate_as);
        copied.await.expect("the card is duplicated")
    }
}

/// A patch that sets the fields.
fn setting(fields: Value) -> BlockPatch {
    BlockPatch {
        updated_fields: serde_json::from_value(fields).expect("an object"),
        ..BlockPatch::default()
    }
}

fn with_body(mut card: Block, text: &str) -> Block {
    card.body = Some(Body::from_stored(json!({
        "type": "doc",
        "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]
    })));
    card
}

#[track_caller]
fn is_invalid(answer: Result<(), StoreError>, expected: &BlockError) {
    match answer {
        Err(StoreError::InvalidBlock { source, .. }) => {
            assert_eq!(source, *expected, "why the block is refused");
        }
        other => panic!("expected InvalidBlock({expected:?}), got {other:?}"),
    }
}

/// The blocks by their titles.
fn by_title(blocks: &[Block]) -> HashMap<&str, &Block> {
    let titled = blocks.iter().map(|block| (block.title.as_str(), block));
    titled.collect()
}

#[tokio::test]
async fn depths_1_2_3_allowed_and_depth_4_rejected_on_create_and_move() {
    let test = Tree::start().await;
    // Reverse-order batch insert of a 3-level chain succeeds via parents_first.
    let d1 = test.new_card("", "d1");
    let d2 = test.new_card(&d1.id, "d2");
    let d3 = test.new_card(&d2.id, "d3");
    let mut batch = [d3.clone(), d2.clone(), d1.clone()];
    let inserted = test.insert_blocks(&mut batch, &test.user).await;
    inserted.expect("3-level chain in reverse order succeeds");

    // Creating depth 4 under d3 is refused; comments and attachments are still allowed on it.
    test.refuses(&mut [test.new_card(&d3.id, "d4")], &TOO_DEEP)
        .await;
    let comment = test.below(&d3, BlockType::Comment, "c").await;
    let attachment = test.below(&d3, BlockType::Attachment, "a").await;
    test.has_parents(&[(&comment, &d3.id), (&attachment, &d3.id)])
        .await;

    // Leaf card moving under d2 -> depth 3 (allowed); under d3 -> depth 4 (rejected).
    let leaf = test.root("leaf").await;
    let leaf_comment = test.below(&leaf, BlockType::Comment, "lc").await;
    test.moved(&leaf, &d2.id).await;
    is_invalid(test.put_below(&leaf, &d3.id).await, &TOO_DEEP);
    test.has_parents(&[(&leaf_comment, &leaf.id), (&leaf, &d2.id)])
        .await;

    // Subtree height check: moving height-2 subtree under depth-1 succeeds (child -> depth 3),
    // but moving it under depth-2 fails because child would be depth 4.
    let sub_root = test.root("sub-root").await;
    let sub_child = test.card(&sub_root, "sub-child").await;
    let other_root = test.root("other-root").await;
    test.moved(&sub_root, &other_root.id).await;
    is_invalid(test.put_below(&sub_root, &d2.id).await, &TOO_DEEP);
    test.has_parents(&[(&sub_child, &sub_root.id)]).await;

    // Height-3 subtree (d1 -> d2 -> d3) cannot move under any card, but moving to root is ok.
    is_invalid(test.put_below(&d1, &other_root.id).await, &TOO_DEEP);
    test.moved(&d1, "").await;
}

#[tokio::test]
async fn self_reference_and_cycles_are_rejected() {
    let test = Tree::start().await;
    // Live 3-node chain: root -> child -> grand.
    let root = test.root("root").await;
    let child = test.card(&root, "child").await;
    let grand = test.card(&child, "grand").await;
    // Self, 2-node cycle (root -> child), and 3-node cycle (root -> grand).
    for target in [&root, &child, &grand] {
        let moved = test.put_below(&root, &target.id).await;
        is_invalid(moved, &BlockError::ParentBelowBlock);
    }

    // New cards below themselves, and brand-new 2-node and 3-node cycles, store nothing.
    for length in 1..=3 {
        let new = |at: usize| test.new_card("", &format!("{at} of a cycle of {length}"));
        let mut cycle: Vec<Block> = (0..length).map(new).collect();
        for at in 0..length {
            cycle[at].parent_id = cycle[(at + 1) % length].id.clone();
        }
        test.refuses(&mut cycle, &BlockError::ParentBelowBlock)
            .await;
    }
}

#[tokio::test]
async fn invalid_parents_and_template_constraints_are_rejected() {
    let test = Tree::start().await;
    let others = common::create_test_boards(&test, &test.ws, &test.user, 1).await;
    let foreign = new_block(&others[0].id, "", BlockType::Card);
    let foreign = test.save(foreign).await;
    let root = test.root("root").await;
    let child = test.card(&root, "child").await;
    let view = test.save(test.unsaved("", BlockType::View, "v")).await;
    let attachment = test.below(&root, BlockType::Attachment, "att").await;
    let comment = test.below(&root, BlockType::Comment, "cm").await;
    let template = test.save(test.new_template("", "tmpl")).await;
    let trashed = test.root("trashed").await;
    test.trash(&trashed).await;
    for (parent_id, expected) in [
        (&new_id(), BlockError::ParentNotOnContainer),
        (&foreign.id, BlockError::ParentNotOnContainer),
        (&trashed.id, BlockError::ParentNotOnContainer),
        (&view.id, BlockError::CardNotBelowCard),
        (&attachment.id, BlockError::CardNotBelowCard),
        (&comment.id, BlockError::ParentIsComment),
        (&template.id, BlockError::CardBelowTemplate),
    ] {
        test.refuses(&mut [test.new_card(parent_id, "bad")], &expected)
            .await;
    }

    // Template card cannot have a parent on create or via patch.
    let below_block = BlockError::TemplateCardBelowBlock;
    let below = test.new_template(&root.id, "bad-tmpl");
    test.refuses(&mut [below], &below_block).await;
    is_invalid(test.make_template(&child).await, &below_block);
    // Card with sub-cards cannot become a template.
    let parent = test.root("parent-only").await;
    test.card(&parent, "sub").await;
    let made = test.make_template(&parent).await;
    is_invalid(made, &BlockError::TemplateCardHasChildren);
}

#[tokio::test]
async fn trash_and_restore_handle_card_hierarchies() {
    let test = Tree::start().await;
    let d1 = with_body(test.new_card("", "d1"), "body-1");
    let d1 = test.save(d1).await;
    let d2 = with_body(test.new_card(&d1.id, "d2"), "body-2");
    let d2 = test.save(d2).await;
    let d3 = test.card(&d2, "d3").await;
    let comment = test.below(&d3, BlockType::Comment, "c3").await;
    let attachment = test.below(&d2, BlockType::Attachment, "a2").await;
    test.subscribe(&d2).await;

    // Deleting d1 moves d1, d2, d3, comment, attachment, and d2's subscription into trash.
    let deleted = test.delete_block_family(&d1.id, &test.user).await;
    let deleted = deleted.expect("deleted family");
    assert_eq!(deleted.len(), 5, "entire family moved to trash");
    assert_eq!(blocks_of(&test, &test.board).await, []);
    let listed = test.get_deleted_cards(&test.board, None).await;
    let listed = listed.expect("deleted cards");
    let listed: Vec<&str> = listed.iter().map(|card| &*card.block.id).collect();
    assert_eq!(listed, [&*d1.id], "only top card of deletion");

    // Restoring d1 restores the full hierarchy and subscriptions intact.
    let restored = test.undelete_block_family(&d1.id, &test.user).await;
    let restored = restored.expect("restored family");
    assert_eq!(restored.len(), 5, "entire family restored");
    test.has_parents(&[
        (&d2, &d1.id),
        (&d3, &d2.id),
        (&comment, &d3.id),
        (&attachment, &d2.id),
    ])
    .await;
    assert!(test.is_subscribed(&d2).await, "restored with sub-card");

    // Delete child d2 (with d3) first, then delete d1; restoring d2 re-roots d2 to ""
    // while preserving d3 below d2.
    test.trash(&d2).await;
    test.trash(&d1).await;
    let back = test.undelete_block(&d2.id, &test.user).await;
    let back = back.expect("d2 re-rooted");
    assert_eq!(back.parent_id, "", "orphaned sub-card re-roots to top");
    test.has_parents(&[(&d3, &d2.id)]).await;
}

#[tokio::test]
async fn restore_refusals_and_purge_handle_card_hierarchies() {
    let test = Tree::start().await;
    let d1 = test.root("d1").await;
    let d2 = with_body(test.new_card(&d1.id, "d2"), "body-2");
    let d2 = test.save(d2).await;
    let d3 = test.card(&d2, "d3").await;
    test.subscribe(&d2).await;

    // Delete d2 (height 2), move d1 under another root (d1 becomes depth 2)
    // -> restoring d2 must fail with NotRestorable(CardTooDeep).
    test.trash(&d2).await;
    let other_root = test.root("other").await;
    test.moved(&d1, &other_root.id).await;
    test.stays_in_the_trash(&d2, &TOO_DEEP).await;
    // Move d1 back to root, make d1 a template -> restoring d2 fails with CardBelowTemplate.
    test.moved(&d1, "").await;
    test.make_template(&d1).await.expect("d1 template");
    let below_template = BlockError::CardBelowTemplate;
    test.stays_in_the_trash(&d2, &below_template).await;

    // Purge clears trashed sub-cards, body versions, and subscriptions.
    test.purge_trash(i64::MAX).await.expect("purged");
    for card in [&d2, &d3] {
        let left = test.get_deleted_block(&card.id).await;
        assert!(left.is_err(), "{} purged from trash", card.title);
    }
    assert!(!test.is_subscribed(&d2).await, "subscription purged");
    let versions = test.body_versions(&d2.id).await.expect("versions");
    assert_eq!(versions, [], "body versions purged");
}

#[tokio::test]
async fn duplicate_container_remaps_card_hierarchy() {
    let test = Tree::start().await;
    // Create child BEFORE parent, then reparent child under parent so oldest_first puts child
    // first.
    let child = test.root("child").await;
    let parent = test.root("parent").await;
    test.moved(&child, &parent.id).await;
    let grand = test.card(&child, "grand").await;
    let titles = CopyTitles {
        copy_of: |title| format!("{title} copy"),
        new_template: "Template",
    };
    let (duplicate_as, changes) = (DuplicateAs::Copy, CopyChanges::default());
    let duplicated = test.duplicate_container(
        &test.board,
        &test.user,
        None,
        duplicate_as,
        &titles,
        changes,
    );
    let (made, _) = duplicated.await.expect("board duplicated");
    let copies = by_title(&made.blocks);
    assert_eq!(copies["parent"].parent_id, "", "a copied root");
    assert_eq!(copies["child"].parent_id, copies["parent"].id);
    assert_eq!(copies["grand"].parent_id, copies["child"].id);
    for original in [&parent, &child, &grand] {
        assert_ne!(copies[&*original.title].id, original.id, "a new id");
    }
}

#[tokio::test]
async fn duplicate_block_preserves_subcards_and_strips_for_template() {
    let test = Tree::start().await;
    let parent = test.root("parent").await;
    let child = test.card(&parent, "child").await;
    let grand = test.card(&child, "grand").await;
    let child_att = test.below(&child, BlockType::Attachment, "att").await;
    let grand_att = test.below(&grand, BlockType::Attachment, "grand-att").await;

    // Duplicating a depth-1 card as Copy preserves all 3 levels and sub-card attachments.
    let made = test.duplicate(&parent, DuplicateAs::Copy).await;
    assert_eq!(made.len(), 5, "root + child + grand + both attachments");
    let copies = by_title(&made);
    assert_eq!(copies["parent"].parent_id, "", "root copy stays root");
    for (copy, below) in [
        ("child", "parent"),
        ("grand", "child"),
        ("att", "child"),
        ("grand-att", "grand"),
    ] {
        assert_eq!(copies[copy].parent_id, copies[below].id, "{copy}");
    }

    // Duplicating a depth-2 card as Copy stays a sibling under parent and keeps grand +
    // attachments.
    let made = test.duplicate(&child, DuplicateAs::Copy).await;
    assert_eq!(made[0].parent_id, parent.id, "under the same parent");
    assert_eq!(made.len(), 4, "child + grand + both attachments");

    // Duplicating as Template clears parent_id and omits descendant cards and their attachments.
    let made = test.duplicate(&child, DuplicateAs::Template).await;
    let [template, attachment] = &made[..] else {
        panic!("template + own attachment only: {made:?}");
    };
    assert_eq!(template.parent_id, "", "template has no parent");
    assert!(template.is_template(), "duplicated as template");
    assert_eq!(attachment.block_type, BlockType::Attachment);
    assert_eq!(attachment.parent_id, template.id);
    test.has_parents(&[(&child_att, &child.id), (&grand_att, &grand.id)])
        .await;
}

/// `Store::duplicate_block` remaps intra-subtree Gantt relation IDs between copied parent
/// and sub-cards to the newly generated copy IDs while keeping relations pointing to
/// external cards on the same board.
#[tokio::test]
async fn duplicate_block_remaps_subcard_gantt_relations_and_keeps_external_cards() {
    let test = Tree::start().await;
    let property = "dep_rel";
    let relation = CardPropertyDefinition::new(property, "Depends On", PropertyType::Relation);
    let patch = ContainerPatch {
        updated_card_properties: vec![relation],
        ..ContainerPatch::default()
    };
    let patched = test.patch_container(&test.board, &patch, &test.user).await;
    patched.expect("relation property added");
    let external = test.root("external").await;
    let parent = test.root("parent").await;
    let c1 = test.card(&parent, "c1").await;
    let c2 = test.card(&parent, "c2").await;
    let relate = async |card: &Block, targets: &[&Block]| {
        let links = targets.iter().map(|target| json!({ "card": target.id }));
        let links: Vec<Value> = links.collect();
        let relations = setting(json!({ "properties": { property: links } }));
        test.patch(card, &relations).await.expect("related");
    };
    relate(&c1, &[&c2, &external]).await;
    relate(&c2, &[&parent]).await;

    let made = test.duplicate(&parent, DuplicateAs::Copy).await;
    let copies = by_title(&made);
    let link = |card: &Block| json!({"card": card.id, "kind": "fs", "lagDays": 0});
    let of_c1 = &copies["c1"].fields["properties"][property];
    let expected = json!([link(copies["c2"]), link(&external)]);
    assert_eq!(*of_c1, expected, "the copied sibling and the external card");
    let of_c2 = &copies["c2"].fields["properties"][property];
    let expected = json!([link(copies["parent"])]);
    assert_eq!(*of_c2, expected, "the copied parent");
}
