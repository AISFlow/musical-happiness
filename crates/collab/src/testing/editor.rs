//! An editor of a body's document, as a client of the server holds one.

use fvoci_model::Body;
use yrs::updates::decoder::Decode;
use yrs::{Doc, Transact, Update};

/// An editor that holds a body's document, as a client of the server does: it
/// takes what the server sends and makes the updates of what it writes.
#[derive(Debug)]
pub struct Editor {
    doc: Doc,
}

impl Editor {
    /// An editor with the client identifier `client` that holds the document of
    /// `state`, a version 1 update the server sent.
    ///
    /// # Panics
    ///
    /// Panics if `state` is no update.
    #[must_use]
    pub fn join(client: u64, state: &[u8]) -> Self {
        let doc = crate::build::doc_of_client(Some(client));
        let editor = Self { doc };
        editor.receive(state);
        editor
    }

    /// Takes an update the server sent.
    ///
    /// # Panics
    ///
    /// Panics if `update` is no update.
    pub fn receive(&self, update: &[u8]) {
        let update = Update::decode_v1(update).expect("the server sends updates");
        self.doc
            .transact_mut()
            .apply_update(update)
            .expect("an update the server sent applies");
    }

    /// Appends a paragraph of `text` and gives the update of it.
    #[must_use]
    pub fn append_paragraph(&self, text: &str) -> Vec<u8> {
        use yrs::{ReadTxn as _, XmlElementPrelim, XmlFragment as _, XmlTextPrelim};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let paragraph = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
            paragraph.push_back(&mut txn, XmlTextPrelim::new(text));
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Appends a paragraph that holds a mention of the user `user_id` and gives the
    /// update of it.
    #[must_use]
    pub fn append_mention(&self, user_id: &str) -> Vec<u8> {
        use yrs::{ReadTxn as _, Xml as _, XmlElementPrelim, XmlFragment as _};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let paragraph = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
            let mention = paragraph.push_back(&mut txn, XmlElementPrelim::empty("mention"));
            mention.insert_attribute(&mut txn, "userId", user_id);
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Appends a board view of the view `view_id` and gives the update of it.
    #[must_use]
    pub fn append_board_view(&self, view_id: &str) -> Vec<u8> {
        use yrs::{ReadTxn as _, Xml as _, XmlElementPrelim, XmlFragment as _};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let view = root.push_back(&mut txn, XmlElementPrelim::empty("boardView"));
            view.insert_attribute(&mut txn, "viewId", view_id);
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Appends an empty element `name` and gives the update of it: of a node no body
    /// has, an update the server repairs.
    #[must_use]
    pub fn append_element(&self, name: &str) -> Vec<u8> {
        use yrs::{ReadTxn as _, XmlElementPrelim, XmlFragment as _};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        root.push_back(&mut self.doc.transact_mut(), XmlElementPrelim::empty(name));
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Types `letters` at the end of the text of the last paragraph and gives the
    /// update of it.
    ///
    /// # Panics
    ///
    /// Panics if what is last is no paragraph of a text.
    #[must_use]
    pub fn type_at_end(&self, letters: &str) -> Vec<u8> {
        use yrs::{ReadTxn as _, Text as _, XmlFragment as _, XmlOut};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let last = root
                .len(&txn)
                .checked_sub(1)
                .and_then(|at| root.get(&txn, at));
            let Some(XmlOut::Element(paragraph)) = last else {
                panic!("the last node is a paragraph: {last:?}");
            };
            let Some(XmlOut::Text(text)) = paragraph.first_child() else {
                panic!("the last paragraph has a text");
            };
            let end = text.len(&txn);
            text.insert(&mut txn, end, letters);
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Adds a column to the first table at the top: an empty cell at the end of
    /// each row, and gives the update of it.
    ///
    /// # Panics
    ///
    /// Panics if there is no table at the top.
    #[must_use]
    pub fn add_table_column(&self) -> Vec<u8> {
        self.edit_table(|txn, table| {
            use yrs::{XmlFragment as _, XmlOut};
            let rows: Vec<_> = table.children(txn).collect();
            for row in rows {
                if let XmlOut::Element(row) = row {
                    let end = row.len(txn);
                    let cell = serde_json::json!({"type": "tableCell", "content": [{"type": "paragraph"}]});
                    crate::build::insert_node(txn, &row, end, &cell);
                }
            }
        })
    }

    /// Adds a row of `cells` empty cells at the end of the first table at the top,
    /// and gives the update of it.
    ///
    /// # Panics
    ///
    /// Panics if there is no table at the top.
    #[must_use]
    pub fn add_table_row(&self, cells: usize) -> Vec<u8> {
        self.edit_table(|txn, table| {
            use yrs::XmlFragment as _;
            let cell = serde_json::json!({"type": "tableCell", "content": [{"type": "paragraph"}]});
            let row = serde_json::json!({"type": "tableRow", "content": vec![cell; cells]});
            let end = table.len(txn);
            crate::build::insert_node(txn, table, end, &row);
        })
    }

    fn edit_table(
        &self,
        edit: impl FnOnce(&mut yrs::TransactionMut<'_>, &yrs::XmlElementRef),
    ) -> Vec<u8> {
        use yrs::{ReadTxn as _, XmlFragment as _, XmlOut};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let table = root
                .children(&txn)
                .find_map(|child| match child {
                    XmlOut::Element(element) if element.tag().as_ref() == "table" => Some(element),
                    _ => None,
                })
                .expect("a table at the top");
            edit(&mut txn, &table);
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// Deletes the last paragraph, or whatever is last, and gives the update of it.
    #[must_use]
    pub fn delete_last(&self) -> Vec<u8> {
        use yrs::{ReadTxn as _, XmlFragment as _};
        let before = self.doc.transact().state_vector();
        let root = self.doc.get_or_insert_xml_fragment(crate::FIELD);
        {
            let mut txn = self.doc.transact_mut();
            let len = root.len(&txn);
            if len > 0 {
                root.remove_range(&mut txn, len - 1, 1);
            }
        }
        self.doc.transact().encode_diff_v1(&before)
    }

    /// The state vector of what the editor holds, version 1.
    #[must_use]
    pub fn state_vector(&self) -> Vec<u8> {
        use yrs::ReadTxn as _;
        use yrs::updates::encoder::Encode as _;
        self.doc.transact().state_vector().encode_v1()
    }

    /// What the editor holds that a holder of `state_vector` (version 1) lacks, as
    /// an update: every deletion it knows of, whoever made it, is in it.
    ///
    /// # Panics
    ///
    /// Panics if `state_vector` is none.
    #[must_use]
    pub fn missing_from(&self, state_vector: &[u8]) -> Vec<u8> {
        use yrs::updates::decoder::Decode as _;
        use yrs::{ReadTxn as _, StateVector};
        let theirs = StateVector::decode_v1(state_vector).expect("a state vector");
        self.doc.transact().encode_diff_v1(&theirs)
    }

    /// The body of what the editor holds.
    ///
    /// # Panics
    ///
    /// Panics if it is no body.
    #[must_use]
    pub fn body(&self) -> Option<Body> {
        crate::project::to_body(&self.doc).expect("an editor holds a body")
    }
}
