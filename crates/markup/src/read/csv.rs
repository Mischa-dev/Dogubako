//! CSV as one table; the first row is the header, as Pandoc reads it.

use crate::util::normalize;
use crate::{Align, Block, Doc, Error, Inline, Table};

pub fn read(input: &[u8]) -> Result<Doc, Error> {
    let mut rdr = ::csv::ReaderBuilder::new()
        .has_headers(false)
        .flexible(true)
        .from_reader(input);
    let mut rows: Vec<Vec<String>> = vec![];
    for rec in rdr.records() {
        let rec = rec.map_err(|e| Error::Input(format!("not valid CSV: {e}")))?;
        rows.push(rec.iter().map(str::to_string).collect());
    }
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell = |s: &str| -> Vec<Block> {
        let v = normalize(vec![Inline::Text(s.trim().to_string())]);
        if v.is_empty() {
            vec![]
        } else {
            vec![Block::Plain(v)]
        }
    };
    let mut it = rows.into_iter().map(|r| {
        let mut r: Vec<Vec<Block>> = r.iter().map(|s| cell(s)).collect();
        r.resize(cols, vec![]);
        r
    });
    let head: Vec<_> = it.next().into_iter().collect();
    let table = Table {
        caption: vec![],
        aligns: vec![Align::Default; cols],
        head,
        rows: it.collect(),
    };
    Ok(Doc {
        blocks: if cols == 0 {
            vec![]
        } else {
            vec![Block::Table(table)]
        },
        ..Default::default()
    })
}
