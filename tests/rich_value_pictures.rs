// SPDX-License-Identifier: MIT
//
// Copyright 2016-2026, Johann Tuffe.

//! Images that a rich value puts in a cell.

#![cfg(feature = "picture")]

use std::io::{Cursor, Write};

use calamine::{Reader, Xlsx};

// A workbook with one sheet whose cells A1, A2, ... each hold one rich value.
// `structures` are the rich value structures, `values` the `<rv>` elements in
// cell order. The media are "placed.png" for images placed in cells, and
// "web.png" for the second of two IMAGE() addresses, the first of which has no
// stored image.
fn rich_value_workbook(structures: &str, values: &[&str]) -> Xlsx<Cursor<Vec<u8>>> {
    const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const DOCUMENT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let rels = |entries: &[(&str, &str, &str)]| {
        let mut out = format!(r#"<Relationships xmlns="{PACKAGE}">"#);
        for (id, kind, target) in entries {
            out +=
                &format!(r#"<Relationship Id="{id}" Type="{DOCUMENT}/{kind}" Target="{target}"/>"#);
        }
        out + "</Relationships>"
    };
    let rows: String = (1..=values.len())
        .map(|n| format!(r#"<row r="{n}"><c r="A{n}" t="e" vm="{n}"><v>#VALUE!</v></c></row>"#))
        .collect();
    let parts = [
        (
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        (
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{MAIN}" xmlns:r="{DOCUMENT}"><sheets><sheet name="S" sheetId="1" r:id="rId1"/></sheets></workbook>"#
            ),
        ),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[("rId1", "worksheet", "worksheets/sheet1.xml")]),
        ),
        (
            "xl/worksheets/sheet1.xml",
            format!(r#"<worksheet xmlns="{MAIN}"><sheetData>{rows}</sheetData></worksheet>"#),
        ),
        (
            "xl/richData/rdrichvaluestructure.xml",
            format!("<rvStructures>{structures}</rvStructures>"),
        ),
        (
            "xl/richData/rdrichvalue.xml",
            format!("<rvData>{}</rvData>", values.concat()),
        ),
        (
            "xl/richData/richValueRel.xml",
            format!(r#"<richValueRels xmlns:r="{DOCUMENT}"><rel r:id="rId1"/></richValueRels>"#),
        ),
        (
            "xl/richData/_rels/richValueRel.xml.rels",
            rels(&[("rId1", "image", "../media/placed.png")]),
        ),
        (
            "xl/richData/rdRichValueWebImage.xml",
            format!(
                r#"<webImagesSrd xmlns:r="{DOCUMENT}"><webImageSrd><address r:id="rId1"/></webImageSrd><webImageSrd><address r:id="rId2"/><blip r:id="rId3"/></webImageSrd></webImagesSrd>"#
            ),
        ),
        (
            "xl/richData/_rels/rdRichValueWebImage.xml.rels",
            rels(&[
                ("rId1", "hyperlink", "https://example.com/lost.png"),
                ("rId2", "hyperlink", "https://example.com/web.png"),
                ("rId3", "image", "../media/web.png"),
            ]),
        ),
        ("xl/media/placed.png", "placed".to_string()),
        ("xl/media/web.png", "web".to_string()),
    ];
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts {
        writer
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    Xlsx::new(writer.finish().unwrap()).unwrap()
}

// The images in cells, as (row, image data).
fn images_in_cells(workbook: &Xlsx<Cursor<Vec<u8>>>) -> Vec<(u32, String)> {
    workbook
        .pictures_with_metadata()
        .into_iter()
        .filter(|picture| !picture.sheet_name.is_empty())
        .map(|picture| (picture.row, String::from_utf8(picture.data).unwrap()))
        .collect()
}

// The image of an IMAGE() formula is found in its cell, and is not taken for
// an image placed in a cell that has the same position in its own list.
#[test]
fn test_xlsx_picture_of_image_function() {
    let structures = concat!(
        r#"<s t="_localImage"><k n="_rvRel:LocalImageIdentifier" t="i"/><k n="CalcOrigin" t="i"/></s>"#,
        // The position is the value of the key that names it, wherever it is.
        r#"<s t="_webimage"><k n="CalcOrigin" t="i"/><k n="WebImageIdentifier" t="i"/></s>"#,
    );
    let workbook = rich_value_workbook(
        structures,
        &[
            r#"<rv s="0"><v>0</v><v>5</v></rv>"#,
            r#"<rv s="1"><v>1</v><v>1</v></rv>"#,
            r#"<rv s="1"><v>1</v><v>0</v></rv>"#,
        ],
    );
    assert_eq!(
        images_in_cells(&workbook),
        [(0, "placed".to_string()), (1, "web".to_string())],
        "the third cell's image was never stored"
    );
}

// A rich value that is no image, such as a linked data type, is no picture.
#[test]
fn test_xlsx_rich_value_that_is_no_picture() {
    let workbook = rich_value_workbook(
        r#"<s t="_linkedentity2"><k n="%EntityServiceId" t="i"/></s>"#,
        &[r#"<rv s="0"><v>0</v></rv>"#],
    );
    assert_eq!(images_in_cells(&workbook), []);
}
