//! The server's own executable reads the text of a PDF when it is started as the child
//! of `fvoci_pdf_text`: `main` hands it over before a runtime, a configuration or a log.

use std::fmt::Write as _;
use std::path::PathBuf;

use fvoci_pdf_text::{ChildCommand, Extractor, Limits};

/// A PDF of one page that says `text` in Helvetica.
fn one_page(text: &str) -> Vec<u8> {
    let content = format!("BT /F1 12 Tf 72 700 Td ({text}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_owned(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    let mut pdf = String::from("%PDF-1.7\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).expect("a string");
    }
    let table = pdf.len();
    let size = objects.len() + 1;
    writeln!(pdf, "xref\n0 {size}\n0000000000 65535 f ").expect("a string");
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").expect("a string");
    }
    write!(
        pdf,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n"
    )
    .expect("a string");
    pdf.into_bytes()
}

/// The server's executable, as the child.
fn servers_executable() -> ChildCommand {
    ChildCommand::of_executable(PathBuf::from(env!("CARGO_BIN_EXE_fvoci-server")))
}

#[tokio::test]
async fn the_servers_executable_reads_the_text_of_a_pdf() {
    let extraction = Extractor::new(servers_executable(), Limits::default())
        .extract(one_page("read by the server"))
        .await
        .expect("the server's executable is the child");
    let pages: Vec<(u32, &str)> = extraction
        .pages()
        .iter()
        .map(|page| (page.number().get(), page.text()))
        .collect();
    assert_eq!(pages, [(1, "read by the server")]);
}

#[tokio::test]
async fn the_servers_executable_says_what_confines_it() {
    // What the server logs as it starts: the child's own steps, on this host.
    let confinement = Extractor::new(servers_executable(), Limits::default())
        .confinement()
        .await
        .expect("the server's executable confines itself");
    assert_eq!(confinement.filtered(), cfg!(target_os = "linux"));
}
