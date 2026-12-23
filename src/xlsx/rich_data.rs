// SPDX-License-Identifier: MIT
//
// Copyright 2016-2026, Johann Tuffe.

//! The images that rich values put in cells, read from `xl/richData/`.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use log::warn;
use quick_xml::events::Event;

use super::{
    col_from_cell_ref, resolve_path, xml_reader, AnchoredPicture, MediaMap, Xlsx, XlsxError,
};
use crate::attrs::{decode_attr, RawAttributes};
use crate::utils::normalize_zip_path;

// The kinds of rich value that are an image. Each points into a list of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RichImageKind {
    // An image placed in a cell.
    Local,
    // An image the IMAGE() function shows.
    Web,
}

impl<RS: Read + Seek> Xlsx<RS> {
    // Read the image relationships of a part of xl/richData/, as a map from
    // relationship id to normalized media path. Empty if the part has none.
    fn read_rich_data_image_rels(
        &mut self,
        path: &str,
    ) -> Result<HashMap<String, Vec<u8>>, XlsxError> {
        let mut rid_to_media: HashMap<String, Vec<u8>> = HashMap::new();
        let mut xml = match xml_reader(&mut self.zip, path, &self.zip_path_cache) {
            None => return Ok(rid_to_media),
            Some(x) => x?,
        };
        let mut buf = Vec::with_capacity(64);
        loop {
            buf.clear();
            match xml.read_event_into(&mut buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                    let (id, target, rel_type) =
                        get_attrs!(e, "Id" => id, "Target" => target, "Type" => typ)?;
                    let is_image = rel_type.is_some_and(|t| t.ends_with("/image"));
                    if is_image {
                        if let Some(id) = id {
                            let id = decode_attr(id)?;
                            if !id.is_empty() {
                                let target = match target {
                                    Some(t) => decode_attr(t)?,
                                    None => String::new(),
                                };
                                let norm = normalize_zip_path(
                                    resolve_path("xl/richData", &target).as_bytes(),
                                );
                                rid_to_media.insert(id, norm);
                            }
                        }
                    }
                }
                Ok(Event::End(e)) if e.local_name().as_ref() == "Relationships" => break,
                Ok(Event::Eof) => break,
                Err(e) => {
                    warn!("{path} is not read to its end: {e}");
                    break;
                }
                _ => (),
            }
        }
        Ok(rid_to_media)
    }

    // Read the list of images that rich values of one kind point into by
    // position, as normalized media paths. Every `entry` element is one
    // position; its image is the relationship id on the element `holder`,
    // which can be the entry itself. An entry without an image, such as a web
    // image that was never downloaded, has an empty path.
    fn read_rich_data_images(
        &mut self,
        part: &str,
        entry: &str,
        holder: &str,
    ) -> Result<Vec<Vec<u8>>, XlsxError> {
        let rid_to_media =
            self.read_rich_data_image_rels(&format!("xl/richData/_rels/{part}.rels"))?;
        let mut images: Vec<Vec<u8>> = Vec::new();
        if rid_to_media.is_empty() {
            return Ok(images);
        }
        let path = format!("xl/richData/{part}");
        let mut xml = match xml_reader(&mut self.zip, &path, &self.zip_path_cache) {
            None => return Ok(images),
            Some(x) => x?,
        };
        let mut buf = Vec::with_capacity(64);
        loop {
            buf.clear();
            match xml.read_event_into(&mut buf) {
                Ok(Event::Start(e)) => {
                    let name = e.local_name();
                    if name.as_ref() == entry {
                        images.push(Vec::new());
                    }
                    if name.as_ref() == holder {
                        // The rId is namespaced (`r:id`).
                        if let (Some(rid), Some(image)) =
                            (e.raw_attr_local("id")?, images.last_mut())
                        {
                            if let Some(media_path) = rid_to_media.get(&decode_attr(rid)?) {
                                image.clone_from(media_path);
                            }
                        }
                    }
                }
                Ok(Event::Eof) => break,
                Err(e) => {
                    warn!("{path} is not read to its end: {e}");
                    break;
                }
                _ => (),
            }
        }
        Ok(images)
    }

    // Read what the rich value structures say about images: for each
    // structure, whether it is an image, of which kind, and which of its
    // values is the position in that kind's list. `None` for a structure that
    // is no image, such as a linked data type.
    fn read_rich_image_structures(
        &mut self,
    ) -> Result<Vec<Option<(RichImageKind, usize)>>, XlsxError> {
        let mut structures = Vec::new();
        let path = "xl/richData/rdrichvaluestructure.xml";
        let mut xml = match xml_reader(&mut self.zip, path, &self.zip_path_cache) {
            None => return Ok(structures),
            Some(x) => x?,
        };
        let mut buf = Vec::with_capacity(64);
        let mut kind = None;
        let mut key = 0;
        loop {
            buf.clear();
            match xml.read_event_into(&mut buf) {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "s" => {
                    kind = match e.raw_attr("t")? {
                        Some("_localImage") => Some(RichImageKind::Local),
                        Some("_webimage") => Some(RichImageKind::Web),
                        _ => None,
                    };
                    key = 0;
                    structures.push(None);
                }
                Ok(Event::Start(e)) if e.local_name().as_ref() == "k" => {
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
                Ok(Event::Eof) => break,
                Err(e) => {
                    warn!("{path} is not read to its end: {e}");
                    break;
                }
                _ => (),
            }
        }
        Ok(structures)
    }

    // Parse xl/richData/ to find images embedded via Excel 365 rich data: the
    // ones placed in a cell and the ones the IMAGE() function shows.
    pub(super) fn read_rich_data_pictures(
        &mut self,
        media: &MediaMap,
        seen: &mut HashSet<Vec<u8>>,
        pics: &mut Vec<AnchoredPicture>,
    ) -> Result<(), XlsxError> {
        let local_images = self.read_rich_data_images("richValueRel.xml", "rel", "rel")?;
        let web_images =
            self.read_rich_data_images("rdRichValueWebImage.xml", "webImageSrd", "blip")?;
        if local_images.is_empty() && web_images.is_empty() {
            return Ok(());
        }
        let structures = self.read_rich_image_structures()?;

        // Find the media path of each rich value that is an image.
        let mut rv_to_media: HashMap<usize, Vec<u8>> = HashMap::new();
        {
            let path = "xl/richData/rdrichvalue.xml";
            let mut xml = match xml_reader(&mut self.zip, path, &self.zip_path_cache) {
                None => return Ok(()),
                Some(x) => x?,
            };
            let mut buf = Vec::with_capacity(64);
            let mut rv_idx: usize = 0;
            let mut image: Option<(RichImageKind, usize)> = None;
            let mut in_v = false;
            let mut v_count: usize = 0;
            let mut img_idx: Option<usize> = None;

            loop {
                buf.clear();
                match xml.read_event_into(&mut buf) {
                    Ok(Event::Start(e)) if e.local_name().as_ref() == "rv" => {
                        image = e
                            .raw_attr("s")?
                            .and_then(|s| s.parse::<usize>().ok())
                            .and_then(|s| structures.get(s).copied().flatten());
                        v_count = 0;
                        img_idx = None;
                    }
                    Ok(Event::Start(e)) if e.local_name().as_ref() == "v" => in_v = true,
                    Ok(Event::Text(e)) if in_v => {
                        if image.is_some_and(|(_, key)| key == v_count) {
                            img_idx = e.xml10_content().trim().parse().ok();
                        }
                    }
                    Ok(Event::End(e)) if e.local_name().as_ref() == "v" => {
                        in_v = false;
                        v_count += 1;
                    }
                    Ok(Event::End(e)) if e.local_name().as_ref() == "rv" => {
                        if let (Some((kind, _)), Some(img_idx)) = (image, img_idx) {
                            let images = match kind {
                                RichImageKind::Local => &local_images,
                                RichImageKind::Web => &web_images,
                            };
                            if let Some(media_path) =
                                images.get(img_idx).filter(|path| !path.is_empty())
                            {
                                rv_to_media.insert(rv_idx, media_path.clone());
                            }
                        }
                        rv_idx += 1;
                    }
                    Ok(Event::Eof) => break,
                    Err(e) => {
                        warn!("{path} is not read to its end: {e}");
                        break;
                    }
                    _ => (),
                }
            }
        }

        if rv_to_media.is_empty() {
            return Ok(());
        }

        // Scan each worksheet for cells carrying a vm (rich-value) attribute.
        for sheet_idx in 0..self.sheets.len() {
            let sheet_name = self.sheets[sheet_idx].0.clone();
            let sheet_path = self.sheets[sheet_idx].1.clone();

            let mut xml = match xml_reader(&mut self.zip, &sheet_path, &self.zip_path_cache) {
                None => continue,
                Some(x) => x?,
            };

            let mut buf = Vec::with_capacity(1024);
            let mut current_row: u32 = 0;

            loop {
                buf.clear();
                match xml.read_event_into(&mut buf) {
                    Ok(Event::Start(e)) if e.local_name().as_ref() == "row" => {
                        if let Some(r) = e.raw_attr("r")? {
                            current_row =
                                atoi_simd::parse::<u32, true, false>(r.as_bytes()).unwrap_or(1) - 1;
                        }
                    }
                    Ok(Event::Start(e)) if e.local_name().as_ref() == "c" => {
                        let (vm, r) = get_attrs!(e, "vm" => vm, "r" => r)?;
                        let vm = vm.and_then(|v| {
                            atoi_simd::parse::<usize, true, false>(v.as_bytes()).ok()
                        });
                        if let Some(vm_val) = vm {
                            let rv_idx = vm_val.saturating_sub(1);
                            if let Some(media_path) = rv_to_media.get(&rv_idx) {
                                if let Some((ext, data)) = media.get(media_path) {
                                    let col = r.map_or(0, col_from_cell_ref);
                                    seen.insert(media_path.clone());
                                    pics.push(AnchoredPicture {
                                        extension: ext.clone(),
                                        data: data.clone(),
                                        sheet_name: sheet_name.clone(),
                                        row: current_row,
                                        col,
                                        name: String::new(),
                                    });
                                }
                            }
                        }
                    }
                    Ok(Event::Eof) => break,
                    Err(e) => return Err(XlsxError::Xml(e)),
                    _ => (),
                }
            }
        }

        Ok(())
    }
}
