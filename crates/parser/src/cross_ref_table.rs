// Copyright 2018 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_cross_ref_table.cpp,
// cpdf_cross_ref_table.h

//! Where the objects of a file are.

use std::collections::BTreeMap;
use std::rc::Rc;

use fxcrt::safe_types::FileSize;

use crate::dictionary::Dictionary;
use crate::parser::MAX_OBJECT_NUMBER;

/// `CPDF_CrossRefTable::ObjectType`. See ISO 32000-1:2008 table 18.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ObjectType {
    #[default]
    Free = 0,
    Normal = 1,
    Compressed = 2,
}

/// `CPDF_CrossRefTable::ObjectInfo`.
///
/// In C++ `pos` and `archive` are a union, and `pos` is read in places
/// whatever the type is. So that those places see what they see in C++
/// (on a little-endian machine), there is one field here, and the archive
/// numbers are its two halves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ObjectInfo {
    pub type_: ObjectType,
    pub is_object_stream_flag: bool,
    pub gennum: u16,
    /// If `type_` is `Normal`, the position of the object in the file.
    /// If `type_` is `Compressed`, [`archive_obj_num`](Self::archive_obj_num)
    /// and [`archive_obj_index`](Self::archive_obj_index) should be used.
    /// In other cases, it is unused.
    pub pos: FileSize,
}

impl ObjectInfo {
    /// `archive.obj_num`: the number of the object stream the object is in.
    #[inline]
    pub fn archive_obj_num(&self) -> u32 {
        self.pos as u64 as u32
    }

    /// `archive.obj_index`: the index of the object in its object stream.
    #[inline]
    pub fn archive_obj_index(&self) -> u32 {
        ((self.pos as u64) >> 32) as u32
    }

    fn set_archive(&mut self, obj_num: u32, obj_index: u32) {
        self.pos = (((obj_index as u64) << 32) | obj_num as u64) as FileSize;
    }
}

/// `CPDF_CrossRefTable`: the trailer of a file and, for each object number,
/// where the object is.
#[derive(Debug, Default)]
pub struct CrossRefTable {
    trailer: Option<Rc<Dictionary>>,
    /// `trailer` can be the dictionary part of a XRef stream object. Since
    /// it is inline, it has no object number. Store the stream's object
    /// number, or 0 if there is none.
    trailer_object_number: u32,
    objects_info: BTreeMap<u32, ObjectInfo>,
}

impl CrossRefTable {
    /// `CPDF_CrossRefTable::MergeUp`: merge cross reference tables. Apply
    /// `top` on `current`.
    pub fn merge_up(
        current: Option<Box<CrossRefTable>>,
        top: Option<Box<CrossRefTable>>,
    ) -> Option<Box<CrossRefTable>> {
        let Some(mut current) = current else {
            return top;
        };

        let Some(top) = top else {
            return Some(current);
        };

        current.update(*top);
        Some(current)
    }

    /// `CPDF_CrossRefTable()`
    pub fn new() -> Self {
        Self::default()
    }

    /// `CPDF_CrossRefTable(RetainPtr<CPDF_Dictionary> trailer, uint32_t
    /// trailer_object_number)`
    pub fn with_trailer(trailer: Option<Rc<Dictionary>>, trailer_object_number: u32) -> Self {
        CrossRefTable {
            trailer,
            trailer_object_number,
            objects_info: BTreeMap::new(),
        }
    }

    /// `CPDF_CrossRefTable::AddCompressed`
    pub fn add_compressed(
        &mut self,
        obj_num: u32,
        archive_obj_num: u32,
        archive_obj_index: u32,
    ) -> bool {
        if obj_num > MAX_OBJECT_NUMBER || archive_obj_num > MAX_OBJECT_NUMBER {
            return false;
        }

        let info = self.objects_info.entry(obj_num).or_default();
        if info.gennum > 0 {
            return true;
        }

        // Don't add known object streams to object streams.
        if info.is_object_stream_flag {
            return true;
        }

        info.type_ = ObjectType::Compressed;
        info.set_archive(archive_obj_num, archive_obj_index);
        info.gennum = 0;

        self.objects_info
            .entry(archive_obj_num)
            .or_default()
            .is_object_stream_flag = true;
        true
    }

    /// `CPDF_CrossRefTable::AddNormal`
    pub fn add_normal(
        &mut self,
        obj_num: u32,
        gen_num: u16,
        is_object_stream: bool,
        pos: FileSize,
    ) -> bool {
        if obj_num > MAX_OBJECT_NUMBER {
            return false;
        }

        let info = self.objects_info.entry(obj_num).or_default();
        if info.gennum > gen_num {
            return true;
        }

        info.type_ = ObjectType::Normal;
        info.is_object_stream_flag |= is_object_stream;
        info.gennum = gen_num;
        info.pos = pos;
        true
    }

    /// `CPDF_CrossRefTable::SetFree`
    pub fn set_free(&mut self, obj_num: u32, gen_num: u16) -> bool {
        if obj_num > MAX_OBJECT_NUMBER {
            return false;
        }

        let info = self.objects_info.entry(obj_num).or_default();
        info.type_ = ObjectType::Free;
        info.gennum = gen_num;
        info.pos = 0;
        true
    }

    /// `CPDF_CrossRefTable::SetTrailer`
    pub fn set_trailer(&mut self, trailer: Option<Rc<Dictionary>>, trailer_object_number: u32) {
        self.trailer = trailer;
        self.trailer_object_number = trailer_object_number;
    }

    /// `trailer_object_number`
    pub fn trailer_object_number(&self) -> u32 {
        self.trailer_object_number
    }

    /// `trailer`
    pub fn trailer(&self) -> Option<&Rc<Dictionary>> {
        self.trailer.as_ref()
    }

    /// `CPDF_CrossRefTable::GetObjectInfo`
    pub fn get_object_info(&self, obj_num: u32) -> Option<&ObjectInfo> {
        self.objects_info.get(&obj_num)
    }

    /// `objects_info`
    pub fn objects_info(&self) -> &BTreeMap<u32, ObjectInfo> {
        &self.objects_info
    }

    /// `CPDF_CrossRefTable::Update`: what `new_cross_ref` says replaces what
    /// this table says about the same thing.
    pub fn update(&mut self, new_cross_ref: CrossRefTable) {
        self.update_info(new_cross_ref.objects_info);
        self.update_trailer(new_cross_ref.trailer);
    }

    /// `CPDF_CrossRefTable::SetObjectMapSize`: objects with object number
    /// >= `size` will be removed.
    pub fn set_object_map_size(&mut self, size: u32) {
        if size == 0 {
            self.objects_info.clear();
            return;
        }

        self.objects_info.split_off(&size);

        self.objects_info.entry(size - 1).or_default();
    }

    /// `CPDF_CrossRefTable::UpdateInfo`
    fn update_info(&mut self, mut new_objects_info: BTreeMap<u32, ObjectInfo>) {
        if new_objects_info.is_empty() {
            return;
        }

        if self.objects_info.is_empty() {
            self.objects_info = new_objects_info;
            return;
        }

        // The C++ walks both maps side by side and copies what only the
        // current map has into the new one. The outcome is the new entry
        // where there is one, with the object stream flag of the current
        // entry, and the current entry elsewhere. When the new map is the
        // smaller one, the same outcome is reached by putting its entries
        // into the current map, which a hostile file can make as large as
        // `MAX_OBJECT_NUMBER` entries.
        if new_objects_info.len() < self.objects_info.len() {
            for (obj_num, mut new) in new_objects_info {
                if let Some(cur) = self.objects_info.get(&obj_num)
                    && new.type_ == ObjectType::Normal
                    && cur.type_ == ObjectType::Normal
                    && cur.is_object_stream_flag
                {
                    new.is_object_stream_flag = true;
                }
                self.objects_info.insert(obj_num, new);
            }
            return;
        }

        for (obj_num, cur) in &self.objects_info {
            match new_objects_info.get_mut(obj_num) {
                Some(new) => {
                    if new.type_ == ObjectType::Normal
                        && cur.type_ == ObjectType::Normal
                        && cur.is_object_stream_flag
                    {
                        new.is_object_stream_flag = true;
                    }
                }
                None => {
                    new_objects_info.insert(*obj_num, *cur);
                }
            }
        }
        self.objects_info = new_objects_info;
    }

    /// `CPDF_CrossRefTable::UpdateTrailer`
    fn update_trailer(&mut self, new_trailer: Option<Rc<Dictionary>>) {
        let Some(new_trailer) = new_trailer else {
            return;
        };

        let Some(trailer) = &self.trailer else {
            self.trailer = Some(new_trailer);
            return;
        };

        new_trailer.set_for_option("XRefStm", trailer.remove_for("XRefStm"));
        new_trailer.set_for_option("Prev", trailer.remove_for("Prev"));

        for key in new_trailer.get_keys() {
            trailer.set_for_option(&key, new_trailer.remove_for(&key));
        }
    }
}

#[cfg(test)]
mod tests {
    // PDFium has no unit test of this file. These check what the parser
    // relies on.

    use super::*;
    use crate::object::Number;

    #[test]
    fn archive_shares_the_bytes_of_pos() {
        let mut table = CrossRefTable::new();
        assert!(table.add_compressed(5, 7, 3));
        let info = *table.get_object_info(5).unwrap();
        assert_eq!(info.type_, ObjectType::Compressed);
        assert_eq!(info.archive_obj_num(), 7);
        assert_eq!(info.archive_obj_index(), 3);
        assert_eq!(info.pos, (3i64 << 32) | 7);
        assert!(table.get_object_info(7).unwrap().is_object_stream_flag);

        // Don't add known object streams to object streams.
        assert!(table.add_compressed(7, 9, 0));
        assert_eq!(table.get_object_info(7).unwrap().type_, ObjectType::Free);

        assert!(!table.add_compressed(MAX_OBJECT_NUMBER + 1, 1, 0));
        assert!(!table.add_normal(MAX_OBJECT_NUMBER + 1, 0, false, 10));
        assert!(!table.set_free(MAX_OBJECT_NUMBER + 1, 0));
    }

    #[test]
    fn higher_generation_is_kept() {
        let mut table = CrossRefTable::new();
        assert!(table.add_normal(1, 2, false, 100));
        assert!(table.add_normal(1, 1, false, 200));
        assert_eq!(table.get_object_info(1).unwrap().pos, 100);
        assert!(table.add_normal(1, 2, false, 300));
        assert_eq!(table.get_object_info(1).unwrap().pos, 300);
        // A compressed entry does not replace one with a generation.
        assert!(table.add_compressed(1, 9, 0));
        assert_eq!(table.get_object_info(1).unwrap().type_, ObjectType::Normal);
    }

    #[test]
    fn set_object_map_size() {
        let mut table = CrossRefTable::new();
        for obj_num in [1, 2, 5, 9] {
            table.add_normal(obj_num, 0, false, obj_num as FileSize * 10);
        }
        table.set_object_map_size(5);
        assert_eq!(
            table.objects_info().keys().copied().collect::<Vec<_>>(),
            [1, 2, 4]
        );
        assert_eq!(table.get_object_info(4).unwrap().type_, ObjectType::Free);
        table.set_object_map_size(0);
        assert!(table.objects_info().is_empty());
    }

    #[test]
    fn merge_up() {
        let old_trailer = Dictionary::new();
        old_trailer.set_for("Size", Number::new_int(3));
        old_trailer.set_for("Prev", Number::new_int(111));
        old_trailer.set_for("Old", Number::new_int(1));
        let mut current = CrossRefTable::with_trailer(Some(old_trailer), 0);
        current.add_normal(1, 0, true, 10);
        current.add_normal(2, 0, false, 20);

        let new_trailer = Dictionary::new();
        new_trailer.set_for("Size", Number::new_int(4));
        new_trailer.set_for("Prev", Number::new_int(222));
        let mut top = CrossRefTable::with_trailer(Some(new_trailer), 7);
        top.add_normal(1, 0, false, 30);
        top.add_normal(3, 0, false, 40);

        let merged = CrossRefTable::merge_up(Some(Box::new(current)), Some(Box::new(top))).unwrap();
        assert_eq!(merged.get_object_info(1).unwrap().pos, 30);
        assert!(merged.get_object_info(1).unwrap().is_object_stream_flag);
        assert_eq!(merged.get_object_info(2).unwrap().pos, 20);
        assert_eq!(merged.get_object_info(3).unwrap().pos, 40);
        let trailer = merged.trailer().unwrap();
        assert_eq!(trailer.get_integer_for("Size"), 4);
        // /Prev stays that of the older table.
        assert_eq!(trailer.get_integer_for("Prev"), 111);
        assert_eq!(trailer.get_integer_for("Old"), 1);
        assert_eq!(merged.trailer_object_number(), 0);
    }
    #[test]
    fn merge_up_is_the_same_whichever_table_is_larger() {
        // The entries of the two tables: object 1 is in both and is an
        // object stream in the older one, object 2 is free in the newer
        // one, the others are in one table only.
        fn fill_current(table: &mut CrossRefTable, more: u32) {
            table.add_normal(1, 0, true, 10);
            table.add_normal(2, 0, true, 20);
            table.add_compressed(4, 1, 3);
            for obj_num in 100..100 + more {
                table.add_normal(obj_num, 0, false, FileSize::from(obj_num));
            }
        }
        fn fill_top(table: &mut CrossRefTable, more: u32) {
            table.add_normal(1, 0, false, 30);
            table.set_free(2, 1);
            table.add_normal(3, 0, false, 40);
            for obj_num in 200..200 + more {
                table.add_normal(obj_num, 0, false, FileSize::from(obj_num));
            }
        }

        for (more_current, more_top) in [(0, 0), (10, 0), (0, 10), (1, 0), (0, 1)] {
            let mut current = CrossRefTable::new();
            fill_current(&mut current, more_current);
            let mut top = CrossRefTable::new();
            fill_top(&mut top, more_top);
            let merged =
                CrossRefTable::merge_up(Some(Box::new(current)), Some(Box::new(top))).unwrap();

            let info = |obj_num| *merged.get_object_info(obj_num).unwrap();
            assert_eq!(info(1).pos, 30);
            assert!(info(1).is_object_stream_flag);
            assert_eq!(info(2).type_, ObjectType::Free);
            assert_eq!(info(2).gennum, 1);
            assert!(!info(2).is_object_stream_flag);
            assert_eq!(info(3).pos, 40);
            assert_eq!(info(4).type_, ObjectType::Compressed);
            assert_eq!(
                (info(4).archive_obj_num(), info(4).archive_obj_index()),
                (1, 3)
            );
            let mut expected = vec![1, 2, 3, 4];
            expected.extend(100..100 + more_current);
            expected.extend(200..200 + more_top);
            assert_eq!(
                merged.objects_info().keys().copied().collect::<Vec<_>>(),
                expected
            );
        }
    }
}
