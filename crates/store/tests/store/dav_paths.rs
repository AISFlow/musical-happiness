//! A WebDAV path resolved in one statement, and properties written in one, are what a step
//! or an instruction at a time makes of them.

use std::collections::HashMap;

use fvoci_model::dav::{DavNode, DavNodeKind};
use fvoci_model::new_id;
use fvoci_store::dav::props::DavLivePropPatch;
use fvoci_store::dav::{DavPathLookup, DavPropOp, PutEmptyDav};
use fvoci_store::{Store, StoreError};

use crate::common;
use crate::dav::{FREE, mkcol};

async fn file(store: &Store, parent_id: &str, actor_id: &str, name: &str) -> String {
    let put = store.put_dav_empty_resource(PutEmptyDav {
        parent_id,
        name,
        content_type: "text/plain",
        actor_id,
        mtime: None,
        reservation: None,
        complete_upload: None,
        guard: FREE,
    });
    put.await.expect("put").node.id
}

/// What the way down `path` from `root` comes to a member at a time, each looked for among
/// the live members of the one before (`members`).
fn a_step_at_a_time(
    members: &HashMap<String, Vec<DavNode>>,
    root: &DavNode,
    path: &[&str],
) -> DavPathLookup {
    let mut ancestors = Vec::new();
    let mut current = root.clone();
    for (index, name) in path.iter().enumerate() {
        if current.kind != DavNodeKind::Collection {
            return DavPathLookup {
                ancestors,
                target: None,
                missing_parent: true,
            };
        }
        let next = members
            .get(&current.id)
            .and_then(|members| members.iter().find(|member| member.name == *name))
            .cloned();
        ancestors.push(current);
        let Some(next) = next else {
            return DavPathLookup {
                ancestors,
                target: None,
                missing_parent: index + 1 < path.len(),
            };
        };
        current = next;
    }
    DavPathLookup {
        ancestors,
        target: Some(current),
        missing_parent: false,
    }
}

/// Every path of up to four of the names, from the root, a collection in it and a file: the
/// same way down as a step at a time, over what is in the trash, a file amid the path and
/// names nobody has.
#[tokio::test]
async fn a_path_is_resolved_as_a_step_at_a_time_resolves_it() {
    let test = common::setup().await;
    let user = common::user(&test, "paths").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let paper = mkcol(&test, &root.id, &user, "논문").await;
    let inner = mkcol(&test, &paper, &user, "논문").await;
    let deep = file(&test, &inner, &user, "a.pdf").await;
    file(&test, &paper, &user, "a.pdf").await;
    // A collection in the trash with a member of its own, and a file that took its name.
    let trashed = mkcol(&test, &root.id, &user, "a.pdf").await;
    file(&test, &trashed, &user, "논문").await;
    test.delete_dav_node(&trashed, &user, &FREE)
        .await
        .expect("trashed");
    file(&test, &root.id, &user, "a.pdf").await;
    let gone = mkcol(&test, &paper, &user, "gone").await;
    file(&test, &gone, &user, "a.pdf").await;
    test.delete_dav_node(&gone, &user, &FREE)
        .await
        .expect("trashed");

    let mut members = HashMap::new();
    for parent in [&root.id, &paper, &inner] {
        let listed = test.list_dav_children_page(parent, None, 100).await;
        members.insert(parent.clone(), listed.expect("listed"));
    }
    let node = async |id: &str| test.get_dav_node(id).await.expect("read").expect("live");
    let names = ["논문", "a.pdf", "gone", "%", ""];
    let mut paths: Vec<Vec<&str>> = vec![Vec::new()];
    for longer in 0..4 {
        for path in paths
            .clone()
            .into_iter()
            .filter(|path| path.len() == longer)
        {
            paths.extend(names.iter().map(|name| [&path[..], &[name]].concat()));
        }
    }
    for start in [&root.id, &paper, &deep] {
        let start = node(start).await;
        // From what is no root one step is the same step: the short paths say it.
        let longest = if start.id == root.id { 4 } else { 2 };
        for path in paths.iter().filter(|path| path.len() <= longest) {
            let found = test.resolve_dav_path(&start.id, path).await.expect("found");
            assert_eq!(found, a_step_at_a_time(&members, &start, path), "{path:?}");
        }
    }
    // Its own trash does not keep a node from being where a path starts, as ever.
    let from_trash = test.resolve_dav_path(&trashed, &[]).await.expect("found");
    assert_eq!(from_trash.target.map(|node| node.id), Some(trashed));
    let (other_org, _) = common::organization(&test.store, "other").await;
    let elsewhere = test.for_org(&other_org).expect("an identifier");
    for (store, start) in [
        (&test.store, new_id()),
        (&test.store, "no identifier".to_owned()),
        (&elsewhere, root.id.clone()),
    ] {
        let missing = store.resolve_dav_path(&start, &["논문"]).await;
        assert!(
            matches!(missing, Err(StoreError::NotFound(_))),
            "{missing:?}"
        );
    }
    test.teardown().await;
}

/// The properties of `node_id`: the namespace, local name and value of each.
async fn props(store: &Store, node_id: &str) -> Vec<[String; 3]> {
    let listed = store.list_dav_props_for_nodes(&[node_id]).await;
    let of_node = listed.expect("listed").remove(node_id).unwrap_or_default();
    of_node
        .into_iter()
        .map(|prop| [prop.namespace, prop.local_name, prop.value_xml])
        .collect()
}

/// The instructions of a `PROPPATCH` say the same all at once as each in a request of its
/// own, whatever they set again, remove and set back; and of a collection's properties the
/// last of a name is kept.
#[tokio::test]
async fn properties_written_at_once_are_those_each_instruction_leaves() {
    let test = common::setup().await;
    let user = common::user(&test, "props").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let set = |namespace, local_name, value_xml| DavPropOp::Set {
        namespace,
        local_name,
        value_xml,
    };
    let remove = |namespace, local_name| DavPropOp::Remove {
        namespace,
        local_name,
    };
    let requests = [
        vec![
            set("urn:a", "kept", "<a/>"),
            set("urn:a", "again", "<a/>"),
            set("urn:a", "again", "<b/>"),
            set("urn:a", "removed", "<a/>"),
            remove("urn:a", "removed"),
            remove("urn:a", "back"),
            set("urn:a", "back", "<c/>"),
            // The same local name of another namespace, and of none, is another property.
            set("urn:b", "kept", "<b/>"),
            set("", "kept", "<none/>"),
        ],
        vec![
            remove("urn:b", "kept"),
            remove("urn:a", "never"),
            set("urn:a", "kept", "<새/>"),
        ],
        vec![],
    ];
    let at_once = file(&test, &root.id, &user, "at-once").await;
    let each = file(&test, &root.id, &user, "each").await;
    for ops in &requests {
        let live = DavLivePropPatch::default;
        test.proppatch_dav_node(&at_once, ops, live(), &FREE)
            .await
            .expect("patched");
        for op in ops {
            test.proppatch_dav_node(&each, &[*op], live(), &FREE)
                .await
                .expect("patched");
        }
        assert_eq!(props(&test, &at_once).await, props(&test, &each).await);
    }
    let left = [
        ["", "kept", "<none/>"],
        ["urn:a", "again", "<b/>"],
        ["urn:a", "back", "<c/>"],
        ["urn:a", "kept", "<새/>"],
    ];
    assert_eq!(props(&test, &at_once).await, left);

    let made = test
        .create_dav_collection(
            &root.id,
            "made",
            &user,
            None,
            &[
                ("urn:a", "x", "<1/>"),
                ("urn:a", "y", "<2/>"),
                ("urn:a", "x", "<3/>"),
            ],
            &FREE,
        )
        .await
        .expect("made");
    assert_eq!(
        props(&test, &made.id).await,
        [["urn:a", "x", "<3/>"], ["urn:a", "y", "<2/>"]]
    );
    test.teardown().await;
}

/// Many properties of one long namespace are removed at the cost of their names: the
/// namespace goes to the database once, not with each of them, and what a node has not is
/// not sent at all.
#[tokio::test]
async fn many_properties_of_one_long_namespace_are_removed_without_a_copy_of_it_for_each() {
    let test = common::setup().await;
    let user = common::user(&test, "namespace").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let node = file(&test, &root.id, &user, "patched").await;
    // A copy for each name would be more than a statement may send.
    let long = format!("urn:{}", "a".repeat(100_000));
    let names: Vec<String> = (0..12_000).map(|n| format!("x{n}")).collect();
    let set = |namespace, local_name| DavPropOp::Set {
        namespace,
        local_name,
        value_xml: "<x/>",
    };
    let had = [
        set(long.as_str(), "x7"),
        set(long.as_str(), "x11999"),
        set(long.as_str(), "kept"),
        set("urn:b", "x7"),
    ];
    test.proppatch_dav_node(&node, &had, DavLivePropPatch::default(), &FREE)
        .await
        .expect("set");
    let gone: Vec<DavPropOp<'_>> = names
        .iter()
        .map(|local_name| DavPropOp::Remove {
            namespace: long.as_str(),
            local_name,
        })
        .collect();
    test.proppatch_dav_node(&node, &gone, DavLivePropPatch::default(), &FREE)
        .await
        .expect("removed");
    assert_eq!(
        props(&test, &node).await,
        [[long.as_str(), "kept", "<x/>"], ["urn:b", "x7", "<x/>"]]
    );
    test.teardown().await;
}

/// A property no node may have fails the request that sets it, though the request removes it
/// or sets it again after: nothing else of it is written.
#[tokio::test]
async fn a_property_no_node_may_have_fails_its_request_whatever_comes_after() {
    let test = common::setup().await;
    let user = common::user(&test, "refused").await;
    let root = test.ensure_personal_root(&user).await.expect("root");
    let node = file(&test, &root.id, &user, "patched").await;
    let set = |local_name, value_xml| DavPropOp::Set {
        namespace: "urn:a",
        local_name,
        value_xml,
    };
    let remove = |local_name| DavPropOp::Remove {
        namespace: "urn:a",
        local_name,
    };
    // Counted in characters, as the table counts them.
    let (longest, past) = ("가".repeat(255), "가".repeat(256));
    let (whole, over) = ("v".repeat(16 * 1024), "v".repeat(16 * 1024 + 1));
    for refused in [
        [set(&past, "<x/>"), remove(&past)],
        [set("again", &over), set("again", "<x/>")],
        [set("empty", ""), remove("empty")],
        [set("", "<x/>"), remove("")],
    ] {
        let ops = [&[set("other", "<x/>")], refused.as_slice()].concat();
        let answered = test
            .proppatch_dav_node(&node, &ops, DavLivePropPatch::default(), &FREE)
            .await;
        assert!(
            matches!(answered, Err(StoreError::InvalidInput(_))),
            "{answered:?}"
        );
        assert_eq!(props(&test, &node).await, [[""; 3]; 0], "nothing of it");
    }
    let most = [set(&longest, &whole), remove(&past)];
    test.proppatch_dav_node(&node, &most, DavLivePropPatch::default(), &FREE)
        .await
        .expect("the longest a node may have");
    assert_eq!(props(&test, &node).await, [["urn:a", &longest, &whole]]);

    let twice = [("urn:a", "x", over.as_str()), ("urn:a", "x", "<x/>")];
    let made = test
        .create_dav_collection(&root.id, "made", &user, None, &twice, &FREE)
        .await;
    assert!(matches!(made, Err(StoreError::InvalidInput(_))), "{made:?}");
    test.teardown().await;
}
