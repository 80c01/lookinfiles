//! reStructuredText and AsciiDoc shown as Markdown is: their text is turned
//! into Markdown, block by block, with the source line of each line
//! (markup/light_markup.rs). No widgets: runs in a worker thread.

#![forbid(unsafe_code)]

use crate::core::file_types::FileKind;
use crate::markup::asciidoc::asciidoc_to_markdown;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::rst::rst_to_markdown;

/// The document parsed for the preview (markdown_parse() says the
/// arguments); None for a kind that is not one of these
pub fn light_markup_parse(
    kind: FileKind,
    text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
) -> Option<Box<MdOut>> {
    let text = String::from_utf8_lossy(crate::glib::until_nul(text));
    let lines = match kind {
        FileKind::Rst => rst_to_markdown(&text),
        FileKind::AsciiDoc => asciidoc_to_markdown(&text),
        _ => return None,
    };
    let markdown = lines.0.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let mut out = markdown_parse(markdown.as_bytes(), doc_path, is_preview, file_name, total_size, true);
    // The lines of the file, not those of the Markdown; they never go back
    let mut last = 0;
    for source in &mut out.sources {
        let line = usize::try_from(source.line).ok().and_then(|l| lines.0.get(l)).map_or(last, |l| l.source as i32);
        last = last.max(line);
        source.line = last;
    }
    Some(out)
}
