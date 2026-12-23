// SPDX-License-Identifier: MIT
//
// Copyright 2016-2026, Johann Tuffe.

//! Images that a rich value puts in a cell.

#![cfg(feature = "picture")]

use std::io::{Cursor, Write};

use calamine::{Reader, Xlsx};

const IMAGE_STRUCTURES: &str = concat!(
    "<rvStructures>",
    r#"<s t="_localImage"><k n="_rvRel:LocalImageIdentifier" t="i"/><k n="CalcOrigin" t="i"/></s>"#,
    // The position is the value of the key that names it, wherever it is.
    r#"<s t="_webimage"><k n="CalcOrigin" t="i"/><k n="WebImageIdentifier" t="i"/></s>"#,
    r#"<s t="_linkedentity2"><k n="%EntityServiceId" t="i"/><k n="Flag" t="r"/></s>"#,
    "</rvStructures>",
);

// The parts of a workbook that say which cell holds which rich value.
struct RichValues<'a> {
    // The structure part; none is written if empty.
    structures: &'a str,
    // The `<rv>` elements.
    values: &'a [&'a str],
    // The metadata part; none is written if empty.
    metadata: &'a str,
    // The rows of the sheet.
    rows: String,
    // Web images, the second of which has a stored image; no part lists them
    // if empty.
    web_images: &'a str,
    // Whether the web images have a relationships part.
    web_relationships: bool,
}

impl<'a> RichValues<'a> {
    // Cells A1, A2, ... that hold the value metadata 1, 2, ...
    fn new(values: &'a [&'a str], cells: usize) -> Self {
        RichValues {
            structures: IMAGE_STRUCTURES,
            values,
            metadata: "",
            rows: (1..=cells)
                .map(|n| {
                    format!(r#"<row r="{n}"><c r="A{n}" t="e" vm="{n}"><v>#VALUE!</v></c></row>"#)
                })
                .collect(),
            web_images: r#"<webImageSrd><address r:id="rId1"/></webImageSrd><webImageSrd><address r:id="rId2"/><blip r:id="rId3"/></webImageSrd>"#,
            web_relationships: true,
        }
    }
}

// Metadata whose blocks 1, 2, ... stand for the rich values at `positions`.
fn metadata(positions: &[usize]) -> String {
    let records: String = positions
        .iter()
        .map(|i| {
            format!(
                r#"<bk><extLst><ext uri="{{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}}"><xlrd:rvb i="{i}"/></ext></extLst></bk>"#
            )
        })
        .collect();
    let blocks: String = (0..positions.len())
        .map(|v| format!(r#"<bk><rc t="2" v="{v}"/></bk>"#))
        .collect();
    // A dynamic array has metadata of its own, which is about no rich value.
    format!(
        r#"<metadata xmlns:xlrd="http://schemas.microsoft.com/office/spreadsheetml/2017/richdata"><metadataTypes><metadataType name="XLDAPR"/><metadataType name="XLRICHVALUE"/></metadataTypes><futureMetadata name="XLDAPR"><bk/></futureMetadata><futureMetadata name="XLRICHVALUE">{records}</futureMetadata><cellMetadata><bk><rc t="1" v="0"/></bk></cellMetadata><valueMetadata>{blocks}</valueMetadata></metadata>"#
    )
}

// A workbook with one sheet "S". The media are "placed0.png" and "placed1.png"
// for images placed in cells, and "web.png" for the image of an IMAGE().
fn rich_value_workbook(rich: &RichValues) -> Xlsx<Cursor<Vec<u8>>> {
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
    let RichValues {
        structures,
        values,
        metadata,
        rows,
        web_images,
        web_relationships,
    } = rich;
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
            structures.to_string(),
        ),
        ("xl/metadata.xml", metadata.to_string()),
        (
            "xl/richData/rdrichvalue.xml",
            format!("<rvData>{}</rvData>", values.concat()),
        ),
        (
            "xl/richData/richValueRel.xml",
            format!(
                r#"<richValueRels xmlns:r="{DOCUMENT}"><rel r:id="rId1"/><rel r:id="rId2"/></richValueRels>"#
            ),
        ),
        (
            "xl/richData/_rels/richValueRel.xml.rels",
            rels(&[
                ("rId1", "image", "../media/placed0.png"),
                ("rId2", "image", "../media/placed1.png"),
            ]),
        ),
        (
            "xl/richData/rdRichValueWebImage.xml",
            if web_images.is_empty() {
                String::new()
            } else {
                format!(r#"<webImagesSrd xmlns:r="{DOCUMENT}">{web_images}</webImagesSrd>"#)
            },
        ),
        (
            "xl/richData/_rels/rdRichValueWebImage.xml.rels",
            if *web_relationships {
                rels(&[
                    ("rId1", "hyperlink", "https://example.com/lost.png"),
                    ("rId2", "hyperlink", "https://example.com/web.png"),
                    ("rId3", "image", "../media/web.png"),
                ])
            } else {
                String::new()
            },
        ),
        ("xl/media/placed0.png", "placed 0".to_string()),
        ("xl/media/placed1.png", "placed 1".to_string()),
        ("xl/media/web.png", "web".to_string()),
    ];
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, content) in parts.iter().filter(|(_, content)| !content.is_empty()) {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(content.as_bytes()).unwrap();
    }
    Xlsx::new(writer.finish().unwrap()).unwrap()
}

// The images in cells, as (row, column, image data).
fn images_in_cells(rich: &RichValues) -> Vec<(u32, u32, String)> {
    rich_value_workbook(rich)
        .pictures_with_metadata()
        .into_iter()
        .filter(|picture| !picture.sheet_name.is_empty())
        .map(|picture| {
            let image = String::from_utf8(picture.data).unwrap();
            (picture.row, picture.col, image)
        })
        .collect()
}

fn image(row: u32, col: u32, data: &str) -> (u32, u32, String) {
    (row, col, data.to_string())
}

const PLACED_0: &str = r#"<rv s="0"><v>0</v><v>5</v></rv>"#;
const PLACED_1: &str = r#"<rv s="0"><v>1</v><v>5</v></rv>"#;
const WEB_LOST: &str = r#"<rv s="1"><v>1</v><v>0</v></rv>"#;
const WEB: &str = r#"<rv s="1"><v>1</v><v>1</v></rv>"#;
const ENTITY: &str = r#"<rv s="2"><v>0</v><v>1</v></rv>"#;

// The image of an IMAGE() formula is found in its cell, and is not taken for
// an image placed in a cell that has the same position in its own list.
#[test]
fn test_xlsx_picture_of_image_function() {
    let images = images_in_cells(&RichValues::new(&[PLACED_0, WEB, WEB_LOST], 3));
    assert_eq!(
        images,
        [image(0, 0, "placed 0"), image(1, 0, "web")],
        "the third cell's image was never stored"
    );
}

// The position of an image is read whole, however its text is written. The text
// of the other values is not part of it.
#[test]
fn test_xlsx_position_of_an_image_as_text() {
    for position in [
        "1",
        "<![CDATA[1]]>",
        "0&#49;",
        "0<![CDATA[1]]>",
        "<!-- 0 -->1",
    ] {
        let value = format!(r#"<rv s="0"><v>{position}</v><v>7</v><v/></rv>"#);
        let images = images_in_cells(&RichValues::new(&[&value], 1));
        assert_eq!(images, [image(0, 0, "placed 1")], "{position}");
    }
    let images = images_in_cells(&RichValues::new(
        &[
            r#"<rv s="0"><v>&none;</v><v>5</v></rv>"#,
            r#"<rv s=" 0 "><v>1</v><v>5</v></rv>"#,
        ],
        2,
    ));
    assert_eq!(images, [image(1, 0, "placed 1")], "one that cannot be read");
}

// A rich value that is no image, such as a linked data type, is no picture.
#[test]
fn test_xlsx_rich_value_that_is_no_picture() {
    assert_eq!(images_in_cells(&RichValues::new(&[ENTITY], 1)), []);
}

// A cell names its rich value through the workbook's metadata. Values nested
// in another value, such as the flag of a country, belong to no cell.
#[test]
fn test_xlsx_rich_value_of_a_cell_is_named_by_metadata() {
    let read = |values: &[&str], positions: &[usize]| {
        images_in_cells(&RichValues {
            metadata: &metadata(positions),
            ..RichValues::new(values, positions.len())
        })
    };
    assert_eq!(read(&[ENTITY, WEB, ENTITY], &[0, 2]), []);
    assert_eq!(read(&[WEB, ENTITY], &[1]), []);
    assert_eq!(
        read(&[ENTITY, WEB, PLACED_1], &[0, 2]),
        [image(1, 0, "placed 1")]
    );
    assert_eq!(
        read(&[PLACED_0, PLACED_1], &[1, 0]),
        [image(0, 0, "placed 1"), image(1, 0, "placed 0")]
    );
    // Metadata that states no value is as good as none.
    let cells = RichValues {
        metadata: "<metadata/>",
        ..RichValues::new(&[PLACED_0, PLACED_1], 2)
    };
    assert_eq!(
        images_in_cells(&cells),
        [image(0, 0, "placed 0"), image(1, 0, "placed 1")]
    );
    // A cell can name metadata that is not there.
    let cells = RichValues {
        metadata: &metadata(&[0]),
        ..RichValues::new(&[PLACED_0, PLACED_1], 2)
    };
    assert_eq!(images_in_cells(&cells), [image(0, 0, "placed 0")]);
}

// An extension in a block of metadata can name its elements as the metadata
// names its own; they are still not the metadata's.
#[test]
fn test_xlsx_extension_in_the_metadata_of_values() {
    let whole = metadata(&[1]);
    for name in [
        "metadata",
        "futureMetadata",
        "valueMetadata",
        "metadataType",
        "bk",
        "rc",
        "rvb",
    ] {
        let extension = format!(
            r#"<extLst><ext uri="{{0}}"><x:{name} xmlns:x="urn:other" name="XLRICHVALUE" t="2" v="7" i="0"/></ext></extLst>"#
        );
        // In the block of a dynamic array, in the block of the rich value before
        // what names it, and in the block a cell names.
        for (at, start, end) in [
            ("<bk/></futureMetadata>", "<bk>", "</bk></futureMetadata>"),
            (
                r#"<ext uri="{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}">"#,
                "",
                r#"<ext uri="{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}">"#,
            ),
            ("</bk></valueMetadata>", "", "</bk></valueMetadata>"),
        ] {
            assert_eq!(whole.matches(at).count(), 1, "{at}");
            let metadata = whole.replace(at, &format!("{start}{extension}{end}"));
            let images = images_in_cells(&RichValues {
                metadata: &metadata,
                ..RichValues::new(&[PLACED_0, PLACED_1], 1)
            });
            assert_eq!(images, [image(0, 0, "placed 1")], "{metadata}");
        }
    }
}

// Beside the element that names the rich value, another of its name says nothing.
#[test]
fn test_xlsx_second_name_of_a_rich_value() {
    let whole = metadata(&[1]);
    let named = r#"<xlrd:rvb i="1"/>"#;
    assert_eq!(whole.matches(named).count(), 1);
    let other = r#"<x:rvb xmlns:x="urn:other" i="0"/>"#;
    for replacement in [
        format!("{named}{other}"),
        format!("{other}{named}"),
        // Its prefix stands for nothing.
        format!(r#"<x:rvb i="0"/>{named}"#),
        format!("<x:other>{other}</x:other>{named}"),
    ] {
        let images = images_in_cells(&RichValues {
            metadata: &whole.replace(named, &replacement),
            ..RichValues::new(&[PLACED_0, PLACED_1], 1)
        });
        assert_eq!(images, [image(0, 0, "placed 1")], "{replacement}");
    }
}

// Elements inside a value, a structure or a web image are not further ones.
#[test]
fn test_xlsx_elements_inside_the_parts_of_rich_values() {
    let holds_a_value = r#"<rv s="2"><v>0</v><v><rv s="0"><v>0</v><v>5</v></rv></v></rv>"#;
    assert_eq!(
        images_in_cells(&RichValues::new(&[holds_a_value, PLACED_1], 2)),
        [image(1, 0, "placed 1")]
    );
    let structures =
        IMAGE_STRUCTURES.replace("<k ", r#"<k><s t="_webimage"><k n="x"/></s></k><k "#);
    assert_ne!(structures, IMAGE_STRUCTURES);
    let images = images_in_cells(&RichValues {
        structures: &structures,
        ..RichValues::new(&[r#"<rv s="0"><v>9</v><v>1</v><v>9</v><v>5</v></rv>"#], 1)
    });
    assert_eq!(images, [image(0, 0, "placed 1")], "a key that holds more");
    let images = images_in_cells(&RichValues {
        web_images: r#"<webImageSrd><x><webImageSrd/></x></webImageSrd><webImageSrd><blip r:id="rId3"/><x><blip r:id="rId9"/></x></webImageSrd>"#,
        ..RichValues::new(&[WEB], 1)
    });
    assert_eq!(images, [image(0, 0, "web")], "a web image that holds more");
}

// XML Schema lets a number have white space around it.
#[test]
fn test_xlsx_white_space_around_the_numbers_of_rich_values() {
    let plain = metadata(&[1]);
    for (number, spaced) in [
        (r#"rvb i="1""#, r#"rvb i=" 1 ""#),
        (r#"rc t="2" v="0""#, r#"rc t=" 2 " v="0""#),
        (r#"rc t="2" v="0""#, "rc t=\"2\" v=\"\n0\t\""),
    ] {
        assert_eq!(plain.matches(number).count(), 1, "{number}");
        let images = images_in_cells(&RichValues {
            metadata: &plain.replace(number, spaced),
            ..RichValues::new(&[PLACED_0, PLACED_1], 1)
        });
        assert_eq!(images, [image(0, 0, "placed 1")], "{spaced}");
    }
    let images = images_in_cells(&RichValues {
        metadata: &plain.replace("2017/richdata", "2017/richda&#116;a"),
        ..RichValues::new(&[PLACED_0, PLACED_1], 1)
    });
    assert_eq!(images, [image(0, 0, "placed 1")], "an escaped namespace");
    let images = images_in_cells(&RichValues {
        rows: r#"<row r="1"><c r="A1" t="e" vm=" 1 "><v>#VALUE!</v></c></row>"#.to_string(),
        ..RichValues::new(&[PLACED_0], 1)
    });
    assert_eq!(images, [image(0, 0, "placed 0")], "the number a cell has");
}

// In a workbook without web images, an image placed in a cell is found without a
// structure that says it is one. With web images, such a value can be either.
#[test]
fn test_xlsx_placed_picture_without_its_structure() {
    let both = [image(0, 0, "placed 0"), image(1, 0, "placed 1")];
    let read = |structures: &str, values: &[&str]| {
        images_in_cells(&RichValues {
            structures,
            web_images: "",
            ..RichValues::new(values, values.len())
        })
    };
    assert_eq!(read("", &[PLACED_0, PLACED_1]), both, "no structure part");
    let unstated = r#"<rv><v>1</v><v>5</v></rv>"#;
    assert_eq!(
        read(IMAGE_STRUCTURES, &[PLACED_0, unstated]),
        both,
        "a value without a structure"
    );
    let cut = r#"<rvStructures><s t="_localImage"><k n="_rvRel:Local"#;
    assert_eq!(read(cut, &[PLACED_0, PLACED_1]), both, "a part cut off");

    let with_web_images = |structures: &str| {
        images_in_cells(&RichValues {
            structures,
            ..RichValues::new(&[WEB, PLACED_0], 2)
        })
    };
    assert_eq!(with_web_images(""), [], "either kind");
    assert_eq!(
        with_web_images(cut),
        [image(1, 0, "placed 0")],
        "only the first structure is stated"
    );
    // A part for web images counts whatever can be read of it.
    for (web_images, web_relationships) in [
        ("<!-- none -->", true),
        ("<webImageSrd><blip r:id=rId3/></webImageSrd>", true),
        (r#"<webImageSrd><blip r:id="rId3"/></webImageSrd>"#, false),
    ] {
        let images = images_in_cells(&RichValues {
            structures: "",
            web_images,
            web_relationships,
            ..RichValues::new(&[PLACED_0], 1)
        });
        assert_eq!(images, [], "{web_images}");
    }
}

// A malformed attribute in a part that only adds images costs the images that
// follow it, not the workbook.
#[test]
fn test_xlsx_malformed_rich_data_does_not_stop_the_workbook() {
    let images = images_in_cells(&RichValues {
        structures: "<rvStructures><s t=_localImage></s></rvStructures>",
        web_images: "",
        ..RichValues::new(&[PLACED_0], 1)
    });
    assert_eq!(images, [image(0, 0, "placed 0")]);

    let images = images_in_cells(&RichValues {
        web_images: "<webImageSrd><blip r:id=rId3/></webImageSrd>",
        ..RichValues::new(&[PLACED_0], 1)
    });
    assert_eq!(images, [image(0, 0, "placed 0")]);

    let images = images_in_cells(&RichValues {
        metadata:
            "<metadata><metadataTypes><metadataType name=XLRICHVALUE/></metadataTypes></metadata>",
        ..RichValues::new(&[PLACED_0], 1)
    });
    assert_eq!(images, [], "which value the cell has is not known");

    // An end without its start ends no metadata.
    let whole = metadata(&[1]);
    let images = images_in_cells(&RichValues {
        metadata: &whole.replace("<cellMetadata>", "</bk></bk><cellMetadata>"),
        ..RichValues::new(&[PLACED_0, PLACED_1], 1)
    });
    assert_eq!(images, [], "which value the cell has is not known");

    // Cut off before the blocks, the metadata does not say that there are none.
    let cut = &whole[..whole.find("<valueMetadata>").unwrap()];
    for (metadata, expected) in [(&whole[..], vec![image(0, 0, "placed 1")]), (cut, vec![])] {
        let images = images_in_cells(&RichValues {
            metadata,
            ..RichValues::new(&[PLACED_0, PLACED_1], 1)
        });
        assert_eq!(images, expected, "{metadata}");
    }
}

// A malformed cell costs the pictures after it on its sheet. Its own error
// comes when the cells are read.
#[test]
fn test_xlsx_malformed_sheet_does_not_stop_the_workbook() {
    for malformed in ["<c r=A2/>", r#"<c r="XFE1" vm="1"/>"#] {
        let images = images_in_cells(&RichValues {
            rows: format!(r#"<row r="1"><c r="A1" vm="1"/></row><row r="2">{malformed}</row>"#),
            ..RichValues::new(&[PLACED_0], 0)
        });
        assert_eq!(images, [image(0, 0, "placed 0")], "{malformed}");
    }
}

// Rows and cells may leave their reference out: each follows the one before.
#[test]
fn test_xlsx_pictures_of_cells_without_a_reference() {
    let images = images_in_cells(&RichValues {
        rows: concat!(
            r#"<row><c><v>1</v></c><c vm="1"/></row>"#,
            r#"<row r="5"><c r="C5"/><c vm="2"/></row>"#,
            r#"<row><c vm="1"/></row>"#,
            r#"<row><c r="B9" vm="2"/></row>"#,
        )
        .to_string(),
        ..RichValues::new(&[PLACED_0, PLACED_1], 0)
    });
    assert_eq!(
        images,
        [
            image(0, 1, "placed 0"),
            image(4, 3, "placed 1"),
            image(5, 0, "placed 0"),
            image(8, 1, "placed 1")
        ]
    );
}
