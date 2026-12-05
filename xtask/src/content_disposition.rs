//! `cargo xtask check`, in the step "layers": where the server writes `Content-Disposition`.
//!
//! A download names its file in one place, `fvoci_server::api::disposition`: the name
//! every system takes, in both `filename` and `filename*`, or an error the route returns.
//! A header written anywhere else names it another way (no `filename*`, a name that ends
//! the header, a silent `attachment` with no name), so the production code
//! ([`crate::production`]) names the header in that module alone: neither the constant
//! `CONTENT_DISPOSITION`, by whatever path or under whatever name it is brought in, nor a
//! text that holds `content-disposition` in any case (a whole header line written by
//! hand as much as its name), in code or in a macro. Attributes are not read: the
//! contract's description of a response names the header it carries.

use anyhow::Result;
use proc_macro2::{TokenStream, TokenTree};
use syn::visit::{self, Visit};

use crate::guard::{Guard, Place, Switch};
use crate::guards::{Found, Workspace};
use crate::production::Source;

pub(crate) const GUARD: Guard = Guard {
    name: "content disposition",
    switch: Switch::On,
    fix: "offer the download through fvoci_server::api::disposition::content_disposition, \
          and handle the error it returns",
};

/// The one module that writes the header.
const HELPER: &[&str] = &["fvoci_server", "api", "disposition"];

/// The name of the header's constant in `http::header`.
const CONSTANT: &str = "CONTENT_DISPOSITION";

/// The name of the header, which a text that holds it names it by, in any case.
const HEADER: &str = "content-disposition";

/// The guard's places in the workspace.
///
/// # Errors
///
/// Fails if a source cannot be read.
pub(crate) fn places(workspace: &Workspace) -> Result<Found> {
    let sources = workspace.rust()?;
    Ok((format!("{} sources", sources.len()), find(sources)))
}

/// The places of `sources` outside the helper's module that name the header.
pub(crate) fn find(sources: &[Source]) -> Vec<Place> {
    let mut places = Vec::new();
    for source in sources.iter().filter(|source| !source.is_in(HELPER)) {
        let mut reader = Reader::default();
        reader.visit_file(&source.syntax);
        places.extend(
            reader
                .lines
                .into_iter()
                .map(|(line, what)| Place::new(&source.file, line, what)),
        );
    }
    places
}

/// The lines of a file that name the header, with how.
#[derive(Default)]
struct Reader {
    lines: Vec<(usize, &'static str)>,
}

impl Reader {
    fn name(&mut self, line: usize, name: &str) {
        if name == CONSTANT {
            self.lines
                .push((line, "names CONTENT_DISPOSITION outside api::disposition"));
        }
    }

    fn text(&mut self, line: usize, text: &str) {
        if text.to_ascii_lowercase().contains(HEADER) {
            self.lines.push((
                line,
                "names the header content-disposition outside api::disposition",
            ));
        }
    }

    /// The names and texts among the tokens of a macro, which syn leaves unparsed.
    fn tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Ident(name) => self.name(name.span().start().line, &name.to_string()),
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    let line = literal.span().start().line;
                    match syn::Lit::new(literal) {
                        syn::Lit::Str(text) => self.text(line, &text.value()),
                        syn::Lit::ByteStr(bytes) => {
                            self.text(line, &String::from_utf8_lossy(&bytes.value()));
                        }
                        _ => {}
                    }
                }
                TokenTree::Punct(_) => {}
            }
        }
    }
}

impl<'ast> Visit<'ast> for Reader {
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_ident(&mut self, name: &'ast proc_macro2::Ident) {
        self.name(name.span().start().line, &name.to_string());
    }

    fn visit_lit_str(&mut self, text: &'ast syn::LitStr) {
        self.text(text.span().start().line, &text.value());
    }

    fn visit_lit_byte_str(&mut self, bytes: &'ast syn::LitByteStr) {
        self.text(
            bytes.span().start().line,
            &String::from_utf8_lossy(&bytes.value()),
        );
    }

    fn visit_macro(&mut self, called: &'ast syn::Macro) {
        self.tokens(called.tokens.clone());
        visit::visit_macro(self, called);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::assert_places;

    /// What a probe that passes finds.
    const NONE: [String; 0] = [];

    fn found(module: &[&str], text: &str) -> Vec<String> {
        let module = module.iter().map(|name| (*name).to_owned()).collect();
        let source = Source::parse("crates/x/src/probe.rs", module, text.to_owned())
            .expect("the probe parses");
        find(&[source]).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn the_header_written_outside_the_helper_is_refused() {
        let elsewhere = ["fvoci_server", "api", "files"];
        for text in [
            "use axum::http::header::CONTENT_DISPOSITION;",
            "use axum::http::header::CONTENT_DISPOSITION as SAVED_AS;\nfn a() {}",
            "use axum::http::header::{CONTENT_TYPE, CONTENT_DISPOSITION};",
            "fn a() { let _ = axum::http::header::CONTENT_DISPOSITION; }",
            "fn a() { let _ = header::CONTENT_DISPOSITION; }",
            "fn a() { let _ = (\"content-disposition\", \"attachment\"); }",
            "fn a() { let _ = (\"Content-Disposition\", \"attachment\"); }",
            "fn a() { let _ = HeaderName::from_static(\"CONTENT-DISPOSITION\"); }",
            "fn a() { let _ = b\"content-disposition\"; }",
            "fn a() { let _ = vec![(\"content-disposition\", 1)]; }",
            "fn a() { let _ = vec![(header::CONTENT_DISPOSITION, 1)]; }",
            "fn a() { let _ = \"content-disposition: form-data\"; }",
            "fn a() { let _ = b\"Content-Disposition: attachment\\r\\n\"; }",
            "fn a() { let _ = format!(\"Content-Disposition: attachment; filename={x}\"); }",
            "fn a() { write!(out, \"\\r\\nCONTENT-DISPOSITION: inline\").ok(); }",
        ] {
            let places = found(&elsewhere, text);
            assert_eq!(places.len(), 1, "{text}: {places:?}");
            assert!(
                places[0].starts_with("crates/x/src/probe.rs:")
                    && places[0].contains("outside api::disposition"),
                "{places:?}"
            );
        }
        assert_places(
            &found(
                &elsewhere,
                "fn a() {}\nfn b() { let _ = (\"content-disposition\", \"x\"); }\n",
            ),
            &[("crates/x/src/probe.rs:2", "the header content-disposition")],
        );
    }

    #[test]
    fn the_helper_and_what_names_no_header_pass() {
        let text = "use axum::http::header::CONTENT_DISPOSITION;\n\
                    fn a() { let _ = (CONTENT_DISPOSITION, \"content-disposition\"); }";
        assert_eq!(found(HELPER, text), NONE, "the helper writes it");
        let elsewhere = ["fvoci_server", "api", "archive"];
        for text in [
            "#[utoipa::path(get, responses((status = 200, headers((\"Content-Disposition\" = String)))))]\nfn a() {}",
            "/// Sent with `Content-Disposition: attachment`.\nfn a() {}",
            "fn a() { let _ = \"disposition\"; let content_disposition = 1; }",
            "fn a() { let _ = \"content disposition\"; }",
            "use super::disposition::{Disposition, content_disposition};",
        ] {
            assert_eq!(found(&elsewhere, text), NONE, "{text}");
        }
    }
}
