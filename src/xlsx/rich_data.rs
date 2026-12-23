// SPDX-License-Identifier: MIT
//
// Copyright 2016-2026, Johann Tuffe.

//! The images that rich values put in cells, read from `xl/richData/`.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Read, Seek};

use log::warn;
use quick_xml::escape::unescape;
use quick_xml::events::Event;
use quick_xml::name::{NamespaceResolver, ResolveResult};

use super::{
    get_row, get_row_column, resolve_path, xml_reader, AnchoredPicture, MediaMap, XlReader, Xlsx,
    XlsxError, XmlReader,
};
use crate::attrs::{decode_attr, RawAttributes};
use crate::utils::{normalize_zip_path, unescape_entity_to_buffer};

// The kinds of rich value that are an image. Each points into a list of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RichImageKind {
    // An image placed in a cell.
    Local,
    // An image the IMAGE() function shows.
    Web,
}

// The value of a structure that says which image it is.
type ImageKey = (RichImageKind, usize);

// The parts below can hold extensions, whose elements can have any name. A
// part's own elements are told from theirs by their depth: how many elements
// they are in, counting themselves.

// Read an xl/richData/ image relationship part: a map from relationship id to
// normalized media path.
fn parse_image_rels<R: BufRead>(
    xml: &mut XmlReader<R>,
    rid_to_media: &mut HashMap<String, Vec<u8>>,
) -> Result<(), XlsxError> {
    let mut buf = Vec::with_capacity(64);
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf)? {
            Event::Start(e) if e.local_name().as_ref() == "Relationship" => {
                let (id, target, rel_type) =
                    get_attrs!(e, "Id" => id, "Target" => target, "Type" => typ)?;
                if !rel_type.is_some_and(|t| t.ends_with("/image")) {
                    continue;
                }
                let id = id.map(decode_attr).transpose()?.unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let target = target.map(decode_attr).transpose()?.unwrap_or_default();
                let media_path =
                    normalize_zip_path(resolve_path("xl/richData", &target).as_bytes());
                rid_to_media.insert(id, media_path);
            }
            Event::Eof => return Ok(()),
            _ => (),
        }
    }
}

// Read the list of images that rich values of one kind point into by
// position, as normalized media paths. Every `entry` element is one position;
// its image is the relationship id on the element `holder`, which can be the
// entry itself. An entry without an image, such as a web image that was never
// downloaded, has an empty path.
fn parse_images<R: BufRead>(
    xml: &mut XmlReader<R>,
    entry: &str,
    holder: &str,
    rid_to_media: &HashMap<String, Vec<u8>>,
    images: &mut Vec<Vec<u8>>,
) -> Result<(), XlsxError> {
    let holder_depth = if holder == entry { 2 } else { 3 };
    let mut buf = Vec::with_capacity(64);
    let mut depth = 0;
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf)?;
        depth += depth_step(&event);
        match event {
            Event::Start(e) => {
                let name = e.local_name();
                if depth == 2 && name.as_ref() == entry {
                    images.push(Vec::new());
                }
                if depth == holder_depth && name.as_ref() == holder {
                    // The rId is namespaced (`r:id`).
                    if let (Some(rid), Some(image)) = (e.raw_attr_local("id")?, images.last_mut()) {
                        if let Some(media_path) = rid_to_media.get(&decode_attr(rid)?) {
                            image.clone_from(media_path);
                        }
                    }
                }
            }
            Event::Eof => return Ok(()),
            _ => (),
        }
    }
}

// What an event adds to the depth of the reader.
fn depth_step(event: &Event) -> i32 {
    match event {
        Event::Start(_) => 1,
        Event::End(_) => -1,
        _ => 0,
    }
}

// Read what the rich value structures say about images: `None` for a structure
// that is no image, such as a linked data type.
fn parse_structures<R: BufRead>(
    xml: &mut XmlReader<R>,
    structures: &mut Vec<Option<ImageKey>>,
) -> Result<(), XlsxError> {
    let mut buf = Vec::with_capacity(64);
    let mut kind = None;
    let mut key = 0;
    let mut depth = 0;
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf)?;
        depth += depth_step(&event);
        match event {
            Event::Start(e) if depth == 2 && e.local_name().as_ref() == "s" => {
                kind = match e.raw_attr("t")? {
                    Some("_localImage") => Some(RichImageKind::Local),
                    Some("_webimage") => Some(RichImageKind::Web),
                    _ => None,
                };
                key = 0;
                // An image placed in a cell is named by its first value unless
                // the structure says otherwise.
                structures.push(match kind {
                    Some(RichImageKind::Local) => Some((RichImageKind::Local, 0)),
                    _ => None,
                });
            }
            Event::Start(e) if depth == 3 && e.local_name().as_ref() == "k" => {
                let identifies = match kind {
                    Some(RichImageKind::Local) => "_rvRel:LocalImageIdentifier",
                    Some(RichImageKind::Web) => "WebImageIdentifier",
                    None => continue,
                };
                if e.raw_attr("n")? == Some(identifies) {
                    if let (Some(kind), Some(structure)) = (kind, structures.last_mut()) {
                        *structure = Some((kind, key));
                    }
                }
                key += 1;
            }
            Event::Eof => return Ok(()),
            _ => (),
        }
    }
}

// Read which rich values are an image: a map from the position of the value to
// the kind of image and its position in that kind's list. `unstated` stands for
// the structure of a value whose structure the file does not state.
fn parse_values<R: BufRead>(
    xml: &mut XmlReader<R>,
    structures: &[Option<ImageKey>],
    unstated: Option<ImageKey>,
    values: &mut HashMap<usize, ImageKey>,
) -> Result<(), XlsxError> {
    let mut buf = Vec::with_capacity(64);
    let mut position = 0;
    let mut image: Option<ImageKey> = None;
    // Whether the reader is in the one value that is the image's position; the
    // text of any other can be long and says nothing here.
    let mut in_position = false;
    let mut v_count = 0;
    let mut text = String::new();
    let mut depth = 0;
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf)?;
        depth += depth_step(&event);
        match event {
            Event::Start(e) if depth == 2 && e.local_name().as_ref() == "rv" => {
                image = e
                    .raw_attr("s")?
                    .and_then(|s| s.trim().parse::<usize>().ok())
                    .and_then(|s| structures.get(s).copied())
                    .unwrap_or(unstated);
                v_count = 0;
            }
            Event::Start(e) if depth == 3 && e.local_name().as_ref() == "v" => {
                in_position = matches!(image, Some((_, key)) if key == v_count);
                text.clear();
            }
            Event::Text(e) if in_position => text.push_str(&e.xml10_content()),
            Event::CData(e) if in_position => text.push_str(&e.xml10_content()),
            // A reference that stands for no character leaves no position.
            Event::GeneralRef(e) if in_position => {
                in_position = unescape_entity_to_buffer(&e, &mut text).is_ok();
            }
            Event::End(e) if depth == 2 && e.local_name().as_ref() == "v" => {
                if let Some((kind, _)) = image.filter(|_| in_position) {
                    if let Ok(index) = text.trim().parse() {
                        values.insert(position, (kind, index));
                    }
                }
                in_position = false;
                v_count += 1;
            }
            Event::End(e) if depth == 1 && e.local_name().as_ref() == "rv" => position += 1,
            Event::Eof => return Ok(()),
            _ => (),
        }
    }
}

// Read xl/metadata.xml: for each value metadata block, which a cell names by
// its 1-based position (`vm`), the position of the rich value it stands for.
// The block names a record of a metadata type, and the record of the type
// XLRICHVALUE names the rich value.
fn parse_value_metadata<R: BufRead>(
    xml: &mut XmlReader<R>,
    blocks: &mut Vec<Option<usize>>,
) -> Result<(), XlsxError> {
    const RICH_VALUE: &str = "XLRICHVALUE";
    const RICH_DATA: &str = "http://schemas.microsoft.com/office/spreadsheetml/2017/richdata";
    const RICH_EXTENSION: &str = "{3e2802c4-a4d2-4d8b-9148-e3be6c30e623}";
    #[derive(PartialEq)]
    enum Part {
        Other,
        RichValues,
        Cells,
    }
    let mut buf = Vec::with_capacity(64);
    let mut part = Part::Other;
    let mut types = 0;
    let mut rich_type = None;
    let mut records: Vec<Option<usize>> = Vec::new();
    // Whether the reader is in the extension that names the rich value.
    let mut in_rich_extension = false;
    // Another program's extension can have an element with the name of the one
    // that names the rich value, so that one is told by its namespace.
    let mut namespaces = NamespaceResolver::default();
    let mut depth = 0;
    loop {
        buf.clear();
        let event = xml.read_event_into(&mut buf)?;
        depth += depth_step(&event);
        if matches!(event, Event::End(_)) {
            namespaces.pop();
        }
        match event {
            Event::Start(e) => {
                namespaces.push(&e).map_err(quick_xml::Error::from)?;
                match (depth, e.local_name().as_ref()) {
                    (3, "metadataType") => {
                        types += 1;
                        if e.raw_attr("name")? == Some(RICH_VALUE) {
                            rich_type = Some(types);
                        }
                    }
                    (2, "futureMetadata") if e.raw_attr("name")? == Some(RICH_VALUE) => {
                        part = Part::RichValues;
                    }
                    (2, "valueMetadata") => part = Part::Cells,
                    (3, "bk") if part == Part::RichValues => records.push(None),
                    (3, "bk") if part == Part::Cells => blocks.push(None),
                    (5, "ext") => {
                        in_rich_extension = e
                            .raw_attr("uri")?
                            .is_none_or(|uri| uri.trim().eq_ignore_ascii_case(RICH_EXTENSION));
                    }
                    (6, "rvb")
                        if part == Part::RichValues
                            && in_rich_extension
                            && matches!(
                                namespaces.resolve_element(e.name()).0,
                                ResolveResult::Bound(namespace)
                                    if unescape(namespace.as_ref())
                                        .is_ok_and(|name| name == RICH_DATA)
                            ) =>
                    {
                        // The first one counts, should there be another.
                        if let (Some(i), Some(record @ None)) =
                            (e.raw_attr("i")?, records.last_mut())
                        {
                            *record = i.trim().parse().ok();
                        }
                    }
                    (4, "rc") if part == Part::Cells => {
                        let (t, v) = get_attrs!(e, "t" => t, "v" => v)?;
                        let is_rich_value = rich_type.is_some()
                            && t.and_then(|t| t.trim().parse().ok()) == rich_type;
                        if let (true, Some(block)) = (is_rich_value, blocks.last_mut()) {
                            *block = v
                                .and_then(|v| v.trim().parse::<usize>().ok())
                                .and_then(|v| records.get(v).copied().flatten());
                        }
                    }
                    _ => (),
                }
            }
            // Without its end, the part may have named more values, or others.
            Event::End(e) if depth == 0 && e.local_name().as_ref() == "metadata" => return Ok(()),
            // An end without a start: what else was read is not what it seems.
            Event::End(_) if depth <= 0 => {
                return Err(XlsxError::UnexpectedNode("end of an element"))
            }
            Event::End(_) if depth == 1 => part = Part::Other,
            Event::Eof => return Err(XlsxError::XmlEof("metadata")),
            _ => (),
        }
    }
}

// Call `found` with the row, column and `vm` of every cell of a worksheet that
// has one. A row or cell without a reference follows the one before it.
fn scan_rich_cells<R: BufRead>(
    xml: &mut XmlReader<R>,
    mut found: impl FnMut(u32, u32, usize),
) -> Result<(), XlsxError> {
    let mut buf = Vec::with_capacity(1024);
    let mut next_row: u32 = 0;
    let mut current_row: u32 = 0;
    let mut next_col: u32 = 0;
    loop {
        buf.clear();
        match xml.read_event_into(&mut buf)? {
            Event::Start(e) if e.local_name().as_ref() == "row" => {
                current_row = e
                    .raw_attr("r")?
                    .map(get_row)
                    .transpose()?
                    .unwrap_or(next_row);
                next_row = current_row.saturating_add(1);
                next_col = 0;
            }
            Event::Start(e) if e.local_name().as_ref() == "c" => {
                let (vm, r) = get_attrs!(e, "vm" => vm, "r" => r)?;
                let (row, col) = r
                    .map(get_row_column)
                    .transpose()?
                    .unwrap_or((current_row, next_col));
                next_col = col.saturating_add(1);
                if let Some(vm) = vm
                    .and_then(|v| atoi_simd::parse::<usize, true, false>(v.trim().as_bytes()).ok())
                {
                    found(row, col, vm);
                }
            }
            Event::Eof => return Ok(()),
            _ => (),
        }
    }
}

// How much of a part of the workbook was read.
#[derive(Clone, Copy, PartialEq)]
enum PartRead {
    Absent,
    Cut,
    Whole,
}

impl<RS: Read + Seek> Xlsx<RS> {
    // Read a part that only adds images to a workbook. A malformed one is read
    // as far as it goes, so that it does not keep the workbook from opening.
    fn read_image_part(
        &mut self,
        path: &str,
        parse: impl FnOnce(&mut XlReader<'_, RS>) -> Result<(), XlsxError>,
    ) -> Result<PartRead, XlsxError> {
        let Some(xml) = xml_reader(&mut self.zip, path, &self.zip_path_cache) else {
            return Ok(PartRead::Absent);
        };
        match parse(&mut xml?) {
            Ok(()) => Ok(PartRead::Whole),
            Err(e) => {
                warn!("{path} is not read to its end: {e}");
                Ok(PartRead::Cut)
            }
        }
    }

    // The images of one kind, by position, as normalized media paths, and how
    // much of the part that lists them was read.
    fn read_rich_data_images(
        &mut self,
        part: &str,
        entry: &str,
        holder: &str,
    ) -> Result<(Vec<Vec<u8>>, PartRead), XlsxError> {
        let mut rid_to_media = HashMap::new();
        self.read_image_part(&format!("xl/richData/_rels/{part}.rels"), |xml| {
            parse_image_rels(xml, &mut rid_to_media)
        })?;
        let mut images = Vec::new();
        let read = self.read_image_part(&format!("xl/richData/{part}"), |xml| {
            parse_images(xml, entry, holder, &rid_to_media, &mut images)
        })?;
        Ok((images, read))
    }

    // Parse xl/richData/ to find images embedded via Excel 365 rich data: the
    // ones placed in a cell and the ones the IMAGE() function shows.
    pub(super) fn read_rich_data_pictures(
        &mut self,
        media: &MediaMap,
        seen: &mut HashSet<Vec<u8>>,
        pics: &mut Vec<AnchoredPicture>,
    ) -> Result<(), XlsxError> {
        let (local_images, _) = self.read_rich_data_images("richValueRel.xml", "rel", "rel")?;
        let (web_images, web_read) =
            self.read_rich_data_images("rdRichValueWebImage.xml", "webImageSrd", "blip")?;
        if local_images.iter().chain(&web_images).all(Vec::is_empty) {
            return Ok(());
        }
        let mut structures = Vec::new();
        self.read_image_part("xl/richData/rdrichvaluestructure.xml", |xml| {
            parse_structures(xml, &mut structures)
        })?;
        // Without web images, a value whose structure is not stated is taken for
        // an image placed in a cell, whose position is its first value.
        let unstated = (web_read == PartRead::Absent).then_some((RichImageKind::Local, 0));
        let mut values = HashMap::new();
        self.read_image_part("xl/richData/rdrichvalue.xml", |xml| {
            parse_values(xml, &structures, unstated, &mut values)
        })?;

        // Find the media path of each rich value that is an image.
        let mut rv_to_media: HashMap<usize, Vec<u8>> = HashMap::new();
        for (position, (kind, index)) in values {
            let images = match kind {
                RichImageKind::Local => &local_images,
                RichImageKind::Web => &web_images,
            };
            if let Some(media_path) = images.get(index).filter(|path| !path.is_empty()) {
                rv_to_media.insert(position, media_path.clone());
            }
        }

        if rv_to_media.is_empty() {
            return Ok(());
        }

        let mut blocks = Vec::new();
        let metadata_read = self.read_image_part("xl/metadata.xml", |xml| {
            parse_value_metadata(xml, &mut blocks)
        })?;
        // The rich value of a cell, by its `vm`. A file that states no
        // value metadata can only mean the rich values themselves, in their
        // order; one whose metadata cannot be read may well state another.
        let rich_value = |vm: usize| {
            let block = vm.checked_sub(1)?;
            if blocks.is_empty() && metadata_read != PartRead::Cut {
                Some(block)
            } else {
                blocks.get(block).copied().flatten()
            }
        };

        // Scan each worksheet for cells carrying a vm (rich-value) attribute.
        for sheet_idx in 0..self.sheets.len() {
            let sheet_name = self.sheets[sheet_idx].0.clone();
            let sheet_path = self.sheets[sheet_idx].1.clone();

            let find = |xml: &mut XlReader<'_, RS>| {
                scan_rich_cells(xml, |row, col, vm| {
                    let Some(media_path) = rich_value(vm).and_then(|value| rv_to_media.get(&value))
                    else {
                        return;
                    };
                    if let Some((ext, data)) = media.get(media_path) {
                        seen.insert(media_path.clone());
                        pics.push(AnchoredPicture {
                            extension: ext.clone(),
                            data: data.clone(),
                            sheet_name: sheet_name.clone(),
                            row,
                            col,
                            name: String::new(),
                        });
                    }
                })
            };
            // Reading the cells reports a malformed sheet, except for an attribute
            // that only this scan looks at.
            self.read_image_part(&sheet_path, find)?;
        }

        Ok(())
    }
}
