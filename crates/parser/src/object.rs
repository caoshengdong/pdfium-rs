// Copyright 2016 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Original code copyright 2014 Foxit Software Inc. http://www.foxitsoftware.com
//
// Ported from PDFium: core/fpdfapi/parser/cpdf_object.cpp, cpdf_object.h,
// cpdf_boolean.cpp, cpdf_boolean.h, cpdf_number.cpp, cpdf_number.h,
// cpdf_name.cpp, cpdf_name.h, cpdf_null.cpp, cpdf_null.h

//! PDF objects.
//!
//! ISO 32000-1:2008 defines PDF objects. When the parser parses a PDF object,
//! it represents it with [`Object`]s. Take this PDF object for example:
//!
//! ```text
//! 4 0 obj <<
//!   /Type /Pages
//!   /Count 1
//!   /Kids [9 0 R]
//! >>
//! ```
//!
//! Several objects are necessary to represent it:
//! 1) A [`Dictionary`] with object number 4 that contains 3 elements.
//! 2) A [`Name`] for /Pages.
//! 3) A [`Number`] for the count of 1.
//! 4) An [`Array`] for `[9 0 R]`, which contains 1 element.
//! 5) A [`Reference`] that references object 9 0.
//!
//! Object (1) has an object number of 4. All the others are inline objects,
//! which have an object number of 0.
//!
//! In PDFium `CPDF_Object` is a base class and the nine kinds of object are
//! its subclasses, held by `RetainPtr`. Here [`Object`] is an enum of `Rc`s
//! of the nine types: cloning it is copying the `RetainPtr`, matching on it
//! is `AsArray()`, `AsDictionary()` and the rest.
//!
//! Left out: `WriteTo`.

use std::cell::Cell;
use std::collections::HashSet;
use std::fmt;
use std::rc::Rc;

use fxcrt::ByteString;

use crate::array::Array;
use crate::decode::pdf_decode_text;
use crate::dictionary::Dictionary;
use crate::indirect_object_holder::IndirectObjectHolder;
use crate::reference::Reference;
use crate::stream::Stream;
use crate::string::String as PdfString;

/// `CPDF_Object::kInvalidObjNum`
pub const INVALID_OBJ_NUM: u32 = u32::MAX;

/// `CPDF_Object::Type`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ObjectType {
    Boolean = 1,
    Number,
    String,
    Name,
    Array,
    Dictionary,
    Stream,
    Nullobj,
    Reference,
}

/// `CPDF_Object::obj_num_` and `gen_num_`: what every object has.
#[derive(Debug, Default)]
pub(crate) struct ObjectNumbers {
    obj_num: Cell<u32>,
    gen_num: Cell<u32>,
}

impl ObjectNumbers {
    #[inline]
    pub(crate) fn obj_num(&self) -> u32 {
        self.obj_num.get()
    }

    #[inline]
    pub(crate) fn gen_num(&self) -> u32 {
        self.gen_num.get()
    }

    #[inline]
    pub(crate) fn set_obj_num(&self, objnum: u32) {
        self.obj_num.set(objnum);
    }

    #[inline]
    pub(crate) fn set_gen_num(&self, gennum: u32) {
        self.gen_num.set(gennum);
    }
}

/// The methods of `CPDF_Object` about object numbers, for a concrete type
/// with a field `numbers`.
macro_rules! impl_object_numbers {
    ($t:ty) => {
        impl $t {
            /// `CPDF_Object::GetObjNum`
            #[inline]
            pub fn get_obj_num(&self) -> u32 {
                self.numbers.obj_num()
            }

            /// `CPDF_Object::SetObjNum`
            #[inline]
            pub fn set_obj_num(&self, objnum: u32) {
                self.numbers.set_obj_num(objnum);
            }

            /// `CPDF_Object::GetGenNum`
            #[inline]
            pub fn get_gen_num(&self) -> u32 {
                self.numbers.gen_num()
            }

            /// `CPDF_Object::SetGenNum`
            #[inline]
            pub fn set_gen_num(&self, gennum: u32) {
                self.numbers.set_gen_num(gennum);
            }

            /// `CPDF_Object::IsInline`
            #[inline]
            pub fn is_inline(&self) -> bool {
                self.numbers.obj_num() == 0
            }
        }
    };
}
pub(crate) use impl_object_numbers;

/// `CPDF_Boolean`
#[derive(Debug, Default)]
pub struct Boolean {
    numbers: ObjectNumbers,
    value: Cell<bool>,
}

impl_object_numbers!(Boolean);

impl Boolean {
    /// `CPDF_Boolean(bool value)`
    pub fn new(value: bool) -> Rc<Self> {
        Rc::new(Boolean {
            numbers: ObjectNumbers::default(),
            value: Cell::new(value),
        })
    }

    /// The value. PDFium reads it with `GetInteger() != 0`.
    #[inline]
    pub fn get_value(&self) -> bool {
        self.value.get()
    }

    /// `CPDF_Boolean::GetString`
    pub fn get_string(&self) -> ByteString {
        ByteString::from(if self.value.get() { "true" } else { "false" })
    }

    /// `CPDF_Boolean::GetInteger`
    #[inline]
    pub fn get_integer(&self) -> i32 {
        self.value.get() as i32
    }

    /// `CPDF_Boolean::SetString`
    pub fn set_string(&self, str: &[u8]) {
        self.value.set(str == b"true");
    }
}

/// `CPDF_Number`
#[derive(Debug, Default)]
pub struct Number {
    numbers: ObjectNumbers,
    number: Cell<fxcrt::Number>,
}

impl_object_numbers!(Number);

impl Number {
    fn from_number(number: fxcrt::Number) -> Rc<Self> {
        Rc::new(Number {
            numbers: ObjectNumbers::default(),
            number: Cell::new(number),
        })
    }

    /// `CPDF_Number()`: the integer 0.
    pub fn new() -> Rc<Self> {
        Self::from_number(fxcrt::Number::new())
    }

    /// `CPDF_Number(int value)`
    pub fn new_int(value: i32) -> Rc<Self> {
        Self::from_number(fxcrt::Number::from_signed(value))
    }

    /// `CPDF_Number(float value)`
    pub fn new_float(value: f32) -> Rc<Self> {
        Self::from_number(fxcrt::Number::from_float(value))
    }

    /// `CPDF_Number(ByteStringView str)`: the number as it is written in a
    /// file.
    pub fn from_string(str: &[u8]) -> Rc<Self> {
        Self::from_number(fxcrt::Number::from_string(str))
    }

    /// `CPDF_Number::IsInteger`
    #[inline]
    pub fn is_integer(&self) -> bool {
        self.number.get().is_integer()
    }

    /// `CPDF_Number::GetNumber`
    #[inline]
    pub fn get_number(&self) -> f32 {
        self.number.get().get_float()
    }

    /// `CPDF_Number::GetInteger`
    #[inline]
    pub fn get_integer(&self) -> i32 {
        self.number.get().get_signed()
    }

    /// `CPDF_Number::SetString`
    pub fn set_string(&self, str: &[u8]) {
        self.number.set(fxcrt::Number::from_string(str));
    }

    /// `CPDF_Number::GetString`
    pub fn get_string(&self) -> ByteString {
        let number = self.number.get();
        if number.is_integer() {
            ByteString::format_integer(number.get_signed())
        } else {
            // `FloatToString`
            ByteString::format_float(number.get_float())
        }
    }

    /// `CPDF_Number::Clone`
    fn deep_clone(&self) -> Rc<Self> {
        let number = self.number.get();
        if number.is_integer() {
            Number::new_int(number.get_signed())
        } else {
            Number::new_float(number.get_float())
        }
    }
}

/// `CPDF_Name`
#[derive(Debug, Default)]
pub struct Name {
    numbers: ObjectNumbers,
    name: std::cell::RefCell<ByteString>,
}

impl_object_numbers!(Name);

impl Name {
    /// `CPDF_Name(WeakPtr<ByteStringPool> pPool, const ByteString& str)`.
    /// There is no pool here.
    pub fn new(str: impl Into<ByteString>) -> Rc<Self> {
        Rc::new(Name {
            numbers: ObjectNumbers::default(),
            name: std::cell::RefCell::new(str.into()),
        })
    }

    /// `CPDF_Name::GetString`
    pub fn get_string(&self) -> ByteString {
        self.name.borrow().clone()
    }

    /// `CPDF_Name::SetString`
    pub fn set_string(&self, str: &[u8]) {
        *self.name.borrow_mut() = ByteString::from(str);
    }

    /// `CPDF_Name::GetUnicodeText`
    pub fn get_unicode_text(&self) -> std::string::String {
        pdf_decode_text(self.name.borrow().as_bytes())
    }
}

/// `CPDF_Null`
#[derive(Debug, Default)]
pub struct Null {
    numbers: ObjectNumbers,
}

impl_object_numbers!(Null);

impl Null {
    /// `CPDF_Null()`
    pub fn new() -> Rc<Self> {
        Rc::new(Null::default())
    }
}

/// `CPDF_Object`, held as PDFium holds it in a `RetainPtr<CPDF_Object>`:
/// one of the nine kinds of object, shared. Cloning it gives another handle
/// to the same object; [`deep_clone`](Self::deep_clone) copies the object.
#[derive(Clone)]
pub enum Object {
    Boolean(Rc<Boolean>),
    Number(Rc<Number>),
    String(Rc<PdfString>),
    Name(Rc<Name>),
    Array(Rc<Array>),
    Dictionary(Rc<Dictionary>),
    Stream(Rc<Stream>),
    Null(Rc<Null>),
    Reference(Rc<Reference>),
}

macro_rules! impl_from_rc {
    ($($variant:ident($t:ty)),* $(,)?) => {$(
        impl From<Rc<$t>> for Object {
            #[inline]
            fn from(obj: Rc<$t>) -> Self {
                Object::$variant(obj)
            }
        }

        impl From<&Rc<$t>> for Object {
            #[inline]
            fn from(obj: &Rc<$t>) -> Self {
                Object::$variant(Rc::clone(obj))
            }
        }
    )*};
}

impl_from_rc!(
    Boolean(Boolean),
    Number(Number),
    String(PdfString),
    Name(Name),
    Array(Array),
    Dictionary(Dictionary),
    Stream(Stream),
    Null(Null),
    Reference(Reference),
);

/// The address of an object, which is what PDFium compares when it compares
/// `CPDF_Object` pointers.
#[inline]
pub(crate) fn rc_addr<T>(rc: &Rc<T>) -> usize {
    Rc::as_ptr(rc) as usize
}

impl Object {
    pub(crate) fn numbers(&self) -> &ObjectNumbers {
        match self {
            Object::Boolean(o) => &o.numbers,
            Object::Number(o) => &o.numbers,
            Object::String(o) => o.numbers(),
            Object::Name(o) => &o.numbers,
            Object::Array(o) => o.numbers(),
            Object::Dictionary(o) => o.numbers(),
            Object::Stream(o) => o.numbers(),
            Object::Null(o) => &o.numbers,
            Object::Reference(o) => o.numbers(),
        }
    }

    /// The address of the object: its identity.
    pub(crate) fn addr(&self) -> usize {
        match self {
            Object::Boolean(o) => rc_addr(o),
            Object::Number(o) => rc_addr(o),
            Object::String(o) => rc_addr(o),
            Object::Name(o) => rc_addr(o),
            Object::Array(o) => rc_addr(o),
            Object::Dictionary(o) => rc_addr(o),
            Object::Stream(o) => rc_addr(o),
            Object::Null(o) => rc_addr(o),
            Object::Reference(o) => rc_addr(o),
        }
    }

    /// Whether the two handles are of the same object: what comparing two
    /// `CPDF_Object` pointers is in PDFium.
    #[inline]
    pub fn ptr_eq(&self, other: &Object) -> bool {
        self.addr() == other.addr()
    }

    /// `CPDF_Object::GetObjNum`
    #[inline]
    pub fn get_obj_num(&self) -> u32 {
        self.numbers().obj_num()
    }

    /// `CPDF_Object::SetObjNum`
    #[inline]
    pub fn set_obj_num(&self, objnum: u32) {
        self.numbers().set_obj_num(objnum);
    }

    /// `CPDF_Object::GetGenNum`
    #[inline]
    pub fn get_gen_num(&self) -> u32 {
        self.numbers().gen_num()
    }

    /// `CPDF_Object::SetGenNum`
    #[inline]
    pub fn set_gen_num(&self, gennum: u32) {
        self.numbers().set_gen_num(gennum);
    }

    /// `CPDF_Object::IsInline`
    #[inline]
    pub fn is_inline(&self) -> bool {
        self.get_obj_num() == 0
    }

    /// `CPDF_Object::KeyForCache`: the object and generation numbers of an
    /// indirect object, the address of an inline one with the top bit set.
    pub fn key_for_cache(&self) -> u64 {
        if self.is_inline() {
            return (1u64 << 63) | self.addr() as u64;
        }
        ((self.get_obj_num() as u64) << 32) | self.get_gen_num() as u64
    }

    /// `CPDF_Object::GetType`
    pub fn get_type(&self) -> ObjectType {
        match self {
            Object::Boolean(_) => ObjectType::Boolean,
            Object::Number(_) => ObjectType::Number,
            Object::String(_) => ObjectType::String,
            Object::Name(_) => ObjectType::Name,
            Object::Array(_) => ObjectType::Array,
            Object::Dictionary(_) => ObjectType::Dictionary,
            Object::Stream(_) => ObjectType::Stream,
            Object::Null(_) => ObjectType::Nullobj,
            Object::Reference(_) => ObjectType::Reference,
        }
    }

    /// `CPDF_Object::Clone`: a deep copy of the object. A reference in it is
    /// copied as a reference.
    pub fn deep_clone(&self) -> Object {
        match self {
            Object::Boolean(o) => Object::Boolean(Boolean::new(o.get_value())),
            Object::Number(o) => Object::Number(o.deep_clone()),
            Object::String(o) => Object::String(o.deep_clone()),
            Object::Name(o) => Object::Name(Name::new(o.get_string())),
            Object::Null(_) => Object::Null(Null::new()),
            Object::Array(_) | Object::Dictionary(_) | Object::Stream(_) | Object::Reference(_) => {
                // `CloneObjectNonCyclic(false)`, which gives an object for
                // each of these.
                self.clone_object_non_cyclic(false)
                    .unwrap_or_else(|| Object::Null(Null::new()))
            }
        }
    }

    /// `CPDF_Object::CloneDirectObject`: a deep copy of the object in which
    /// each reference is replaced by a copy of the object it points to.
    /// `None` for a reference to nothing.
    pub fn clone_direct_object(&self) -> Option<Object> {
        self.clone_object_non_cyclic(true)
    }

    /// `CPDF_Object::CloneObjectNonCyclic`
    fn clone_object_non_cyclic(&self, direct: bool) -> Option<Object> {
        let mut visited_objs = HashSet::new();
        self.clone_non_cyclic(direct, &mut visited_objs)
    }

    /// `CPDF_Object::CloneNonCyclic`: a deep copy, with the option to copy
    /// what a reference points to in place of the reference when `direct`
    /// is true. `visited` has the objects on the way here, which are not
    /// copied again.
    pub(crate) fn clone_non_cyclic(
        &self,
        direct: bool,
        visited: &mut HashSet<usize>,
    ) -> Option<Object> {
        match self {
            Object::Array(o) => Some(Object::Array(o.clone_non_cyclic(direct, visited))),
            Object::Dictionary(o) => Some(Object::Dictionary(o.clone_non_cyclic(direct, visited))),
            Object::Stream(o) => Some(Object::Stream(o.clone_non_cyclic(direct, visited))),
            Object::Reference(o) => o.clone_non_cyclic(direct, visited),
            _ => Some(self.deep_clone()),
        }
    }

    /// `CPDF_Object::GetString`: the string form of a boolean, a number, a
    /// string or a name, also through a reference. Empty for the others.
    pub fn get_string(&self) -> ByteString {
        match self {
            Object::Boolean(o) => o.get_string(),
            Object::Number(o) => o.get_string(),
            Object::String(o) => o.get_string(),
            Object::Name(o) => o.get_string(),
            Object::Reference(o) => o.get_string(),
            _ => ByteString::new(),
        }
    }

    /// `CPDF_Object::GetUnicodeText`: the text of a string or a name, or of
    /// the data of a stream. Empty for the others, a reference included.
    pub fn get_unicode_text(&self) -> std::string::String {
        match self {
            Object::String(o) => o.get_unicode_text(),
            Object::Name(o) => o.get_unicode_text(),
            Object::Stream(o) => o.get_unicode_text(),
            _ => std::string::String::new(),
        }
    }

    /// `CPDF_Object::GetNumber`: the value of a number, also through a
    /// reference. 0 for the others.
    pub fn get_number(&self) -> f32 {
        match self {
            Object::Number(o) => o.get_number(),
            Object::Reference(o) => o.get_number(),
            _ => 0.0,
        }
    }

    /// `CPDF_Object::GetInteger`: the value of a number or a boolean, also
    /// through a reference. 0 for the others.
    pub fn get_integer(&self) -> i32 {
        match self {
            Object::Boolean(o) => o.get_integer(),
            Object::Number(o) => o.get_integer(),
            Object::Reference(o) => o.get_integer(),
            _ => 0,
        }
    }

    /// `CPDF_Object::SetString`. Can only be called for booleans, numbers,
    /// names and strings; PDFium does not expect to be called for another
    /// object (`NOTREACHED`), here nothing happens.
    pub fn set_string(&self, str: &ByteString) {
        match self {
            Object::Boolean(o) => o.set_string(str.as_bytes()),
            Object::Number(o) => o.set_string(str.as_bytes()),
            Object::String(o) => o.set_string(str.clone()),
            Object::Name(o) => o.set_string(str.as_bytes()),
            _ => debug_assert!(false, "SetString on an object without a string"),
        }
    }

    /// `CPDF_Object::GetDirect`: the object itself, or for a reference the
    /// object it points to, which is parsed if it has not been yet. `None`
    /// for a reference to nothing.
    pub fn get_direct(&self) -> Option<Object> {
        match self {
            Object::Reference(o) => o.get_direct(),
            _ => Some(self.clone()),
        }
    }

    /// `CPDF_Object::GetDict`: a dictionary itself, the dictionary of a
    /// stream, or one of these through a reference.
    pub fn get_dict(&self) -> Option<Rc<Dictionary>> {
        match self {
            Object::Dictionary(o) => Some(Rc::clone(o)),
            Object::Stream(o) => Some(o.get_dict()),
            Object::Reference(o) => o.get_dict(),
            _ => None,
        }
    }

    /// `CPDF_Object::MakeReference`: a reference to this object, which must
    /// be an indirect object (PDFium `CHECK`s it). For a reference, another
    /// reference to the same object.
    pub fn make_reference(&self, holder: &Rc<IndirectObjectHolder>) -> Rc<Reference> {
        match self {
            // Do not allow reference to reference, just create other
            // reference for same object.
            Object::Reference(o) => Reference::new(Some(holder), o.get_ref_obj_num()),
            _ => {
                assert!(!self.is_inline());
                Reference::new(Some(holder), self.get_obj_num())
            }
        }
    }

    /// `CPDF_Object::AsArray`
    #[inline]
    pub fn as_array(&self) -> Option<&Rc<Array>> {
        match self {
            Object::Array(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsBoolean`
    #[inline]
    pub fn as_boolean(&self) -> Option<&Rc<Boolean>> {
        match self {
            Object::Boolean(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsDictionary`
    #[inline]
    pub fn as_dictionary(&self) -> Option<&Rc<Dictionary>> {
        match self {
            Object::Dictionary(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsName`
    #[inline]
    pub fn as_name(&self) -> Option<&Rc<Name>> {
        match self {
            Object::Name(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsNull`
    #[inline]
    pub fn as_null(&self) -> Option<&Rc<Null>> {
        match self {
            Object::Null(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsNumber`
    #[inline]
    pub fn as_number(&self) -> Option<&Rc<Number>> {
        match self {
            Object::Number(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsReference`
    #[inline]
    pub fn as_reference(&self) -> Option<&Rc<Reference>> {
        match self {
            Object::Reference(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsStream`
    #[inline]
    pub fn as_stream(&self) -> Option<&Rc<Stream>> {
        match self {
            Object::Stream(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::AsString`
    #[inline]
    pub fn as_string(&self) -> Option<&Rc<PdfString>> {
        match self {
            Object::String(o) => Some(o),
            _ => None,
        }
    }

    /// `CPDF_Object::IsArray`
    #[inline]
    pub fn is_array(&self) -> bool {
        matches!(self, Object::Array(_))
    }

    /// `CPDF_Object::IsBoolean`
    #[inline]
    pub fn is_boolean(&self) -> bool {
        matches!(self, Object::Boolean(_))
    }

    /// `CPDF_Object::IsDictionary`
    #[inline]
    pub fn is_dictionary(&self) -> bool {
        matches!(self, Object::Dictionary(_))
    }

    /// `CPDF_Object::IsName`
    #[inline]
    pub fn is_name(&self) -> bool {
        matches!(self, Object::Name(_))
    }

    /// `CPDF_Object::IsNull`
    #[inline]
    pub fn is_null(&self) -> bool {
        matches!(self, Object::Null(_))
    }

    /// `CPDF_Object::IsNumber`
    #[inline]
    pub fn is_number(&self) -> bool {
        matches!(self, Object::Number(_))
    }

    /// `CPDF_Object::IsReference`
    #[inline]
    pub fn is_reference(&self) -> bool {
        matches!(self, Object::Reference(_))
    }

    /// `CPDF_Object::IsStream`
    #[inline]
    pub fn is_stream(&self) -> bool {
        matches!(self, Object::Stream(_))
    }

    /// `CPDF_Object::IsString`
    #[inline]
    pub fn is_string(&self) -> bool {
        matches!(self, Object::String(_))
    }
}

/// What the object is, without following references: for messages.
impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.is_inline() {
            write!(f, "{} {} obj ", self.get_obj_num(), self.get_gen_num())?;
        }
        match self {
            Object::Boolean(o) => write!(f, "{}", o.get_value()),
            Object::Number(o) => write!(f, "{}", o.get_string()),
            Object::String(o) => write!(f, "({:?})", o.get_string()),
            Object::Name(o) => write!(f, "/{:?}", o.get_string()),
            Object::Array(o) => f.debug_list().entries(o.objects()).finish(),
            Object::Dictionary(o) => f.debug_map().entries(o.entries()).finish(),
            Object::Stream(o) => write!(
                f,
                "stream of {} bytes {:?}",
                o.get_raw_size(),
                Object::Dictionary(o.get_dict())
            ),
            Object::Null(_) => write!(f, "null"),
            Object::Reference(o) => write!(f, "{} 0 R", o.get_ref_obj_num()),
        }
    }
}

/// `ToArray`
#[inline]
pub fn to_array(obj: Option<Object>) -> Option<Rc<Array>> {
    match obj {
        Some(Object::Array(o)) => Some(o),
        _ => None,
    }
}

/// `ToBoolean`
#[inline]
pub fn to_boolean(obj: Option<Object>) -> Option<Rc<Boolean>> {
    match obj {
        Some(Object::Boolean(o)) => Some(o),
        _ => None,
    }
}

/// `ToDictionary`
#[inline]
pub fn to_dictionary(obj: Option<Object>) -> Option<Rc<Dictionary>> {
    match obj {
        Some(Object::Dictionary(o)) => Some(o),
        _ => None,
    }
}

/// `ToName`
#[inline]
pub fn to_name(obj: Option<Object>) -> Option<Rc<Name>> {
    match obj {
        Some(Object::Name(o)) => Some(o),
        _ => None,
    }
}

/// `ToNumber`
#[inline]
pub fn to_number(obj: Option<Object>) -> Option<Rc<Number>> {
    match obj {
        Some(Object::Number(o)) => Some(o),
        _ => None,
    }
}

/// `ToReference`
#[inline]
pub fn to_reference(obj: Option<Object>) -> Option<Rc<Reference>> {
    match obj {
        Some(Object::Reference(o)) => Some(o),
        _ => None,
    }
}

/// `ToStream`
#[inline]
pub fn to_stream(obj: Option<Object>) -> Option<Rc<Stream>> {
    match obj {
        Some(Object::Stream(o)) => Some(o),
        _ => None,
    }
}

/// `ToString`
#[inline]
pub fn to_string(obj: Option<Object>) -> Option<Rc<PdfString>> {
    match obj {
        Some(Object::String(o)) => Some(o),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::excessive_precision)]
mod tests {
    // Ported from PDFium: core/fpdfapi/parser/cpdf_object_unittest.cpp,
    // cpdf_number_unittest.cpp

    use std::collections::BTreeSet;

    use fxcrt::{FloatRect, Matrix};

    use super::*;
    use crate::stream_acc::StreamAcc;
    use crate::test_support::InvalidSeekableReadStream;

    fn string(str: &str) -> Rc<PdfString> {
        PdfString::new(ByteString::from(str))
    }

    /// `PDFObjectsTest`
    struct PdfObjectsTest {
        obj_holder: Rc<IndirectObjectHolder>,
        direct_objs: Vec<Object>,
        direct_obj_types: Vec<ObjectType>,
        ref_objs: Vec<Object>,
        dict_obj: Rc<Dictionary>,
        stream_dict_obj: Rc<Dictionary>,
        array_obj: Rc<Array>,
        indirect_obj_nums: Vec<u32>,
    }

    impl PdfObjectsTest {
        /// `SetUp`
        fn new() -> Self {
            // Initialize different kinds of objects.
            // Boolean objects.
            let boolean_false_obj = Boolean::new(false);
            let boolean_true_obj = Boolean::new(true);
            // Number objects.
            let number_int_obj = Number::new_int(1245);
            let number_float_obj = Number::new_float(9.00345);
            // String objects.
            let str_reg_obj = PdfString::from_wide("A simple test");
            let str_spec_obj = PdfString::from_wide("\t\n");
            // Name object.
            let name_obj = Name::new("space");
            // Array object.
            let array_obj = Array::new();
            array_obj.insert_at(0, Number::new_int(8902));
            array_obj.insert_at(1, Name::new("address"));
            // Dictionary object.
            let dict_obj = Dictionary::new();
            dict_obj.set_for("bool", Boolean::new(false));
            dict_obj.set_for("num", Number::new_float(0.23));
            // Stream object.
            const CONTENTS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
            let stream_dict_obj = Dictionary::new();
            stream_dict_obj.set_for("key1", PdfString::from_wide(" test dict"));
            stream_dict_obj.set_for("key2", Number::new_int(-1));
            let stream_obj = Stream::from_data(CONTENTS.to_vec(), Rc::clone(&stream_dict_obj));
            // Null Object.
            let null_obj = Null::new();
            // All direct objects.
            let direct_objs: Vec<Object> = vec![
                (&boolean_false_obj).into(),
                (&boolean_true_obj).into(),
                (&number_int_obj).into(),
                (&number_float_obj).into(),
                (&str_reg_obj).into(),
                (&str_spec_obj).into(),
                (&name_obj).into(),
                (&array_obj).into(),
                (&dict_obj).into(),
                (&stream_obj).into(),
                (&null_obj).into(),
            ];
            let direct_obj_types = vec![
                ObjectType::Boolean,
                ObjectType::Boolean,
                ObjectType::Number,
                ObjectType::Number,
                ObjectType::String,
                ObjectType::String,
                ObjectType::Name,
                ObjectType::Array,
                ObjectType::Dictionary,
                ObjectType::Stream,
                ObjectType::Nullobj,
            ];

            // Indirect references to indirect objects.
            let obj_holder = IndirectObjectHolder::new();
            let indirect_obj_nums: Vec<u32> = [1usize, 2, 5, 6, 7, 8, 9]
                .iter()
                .map(|&i| obj_holder.add_indirect_object(direct_objs[i].deep_clone()))
                .collect();
            let ref_objs = indirect_obj_nums
                .iter()
                .map(|&objnum| Object::Reference(Reference::new(Some(&obj_holder), objnum)))
                .collect();

            PdfObjectsTest {
                obj_holder,
                direct_objs,
                direct_obj_types,
                ref_objs,
                dict_obj,
                stream_dict_obj,
                array_obj,
                indirect_obj_nums,
            }
        }
    }

    /// `PDFObjectsTest::Equal`
    fn equal(obj1: Option<&Object>, obj2: Option<&Object>) -> bool {
        let (obj1, obj2) = match (obj1, obj2) {
            (None, None) => return true,
            (Some(obj1), Some(obj2)) => (obj1, obj2),
            _ => return false,
        };
        if obj1.ptr_eq(obj2) {
            return true;
        }
        if obj1.get_type() != obj2.get_type() {
            return false;
        }
        match (obj1, obj2) {
            (Object::Boolean(_), _) => obj1.get_integer() == obj2.get_integer(),
            (Object::Number(n1), Object::Number(n2)) => {
                n1.is_integer() == n2.is_integer() && obj1.get_integer() == obj2.get_integer()
            }
            (Object::String(_), _) | (Object::Name(_), _) => obj1.get_string() == obj2.get_string(),
            (Object::Array(array1), Object::Array(array2)) => {
                if array1.size() != array2.size() {
                    return false;
                }
                (0..array1.size()).all(|i| {
                    equal(
                        array1.get_object_at(i).as_ref(),
                        array2.get_object_at(i).as_ref(),
                    )
                })
            }
            (Object::Dictionary(dict1), Object::Dictionary(dict2)) => {
                if dict1.size() != dict2.size() {
                    return false;
                }
                dict1
                    .entries()
                    .iter()
                    .all(|(key, value)| equal(Some(value), dict2.get_object_for(key).as_ref()))
            }
            (Object::Null(_), _) => true,
            (Object::Stream(stream1), Object::Stream(stream2)) => {
                // Compare dictionaries.
                if !equal(
                    Some(&stream1.get_dict().into()),
                    Some(&stream2.get_dict().into()),
                ) {
                    return false;
                }

                let mut stream_acc1 = StreamAcc::new(Rc::clone(stream1));
                stream_acc1.load_all_data_raw();
                let mut stream_acc2 = StreamAcc::new(Rc::clone(stream2));
                stream_acc2.load_all_data_raw();
                stream_acc1.get_span() == stream_acc2.get_span()
            }
            (Object::Reference(r1), Object::Reference(r2)) => {
                r1.get_ref_obj_num() == r2.get_ref_obj_num()
            }
            _ => false,
        }
    }

    #[test]
    fn pdf_objects_test_get_string() {
        let t = PdfObjectsTest::new();
        let direct_obj_results = [
            "false",
            "true",
            "1245",
            "9.00345",
            "A simple test",
            "\t\n",
            "space",
            "",
            "",
            "",
            "",
        ];
        // Check for direct objects.
        for (obj, expected) in t.direct_objs.iter().zip(direct_obj_results) {
            assert_eq!(obj.get_string(), expected);
        }

        // Check indirect references.
        let indirect_obj_results = ["true", "1245", "\t\n", "space", "", "", ""];
        for (obj, expected) in t.ref_objs.iter().zip(indirect_obj_results) {
            assert_eq!(obj.get_string(), expected);
        }
    }

    #[test]
    fn pdf_objects_test_get_unicode_text() {
        let t = PdfObjectsTest::new();
        let direct_obj_results = [
            "",
            "",
            "",
            "",
            "A simple test",
            "\t\n",
            "space",
            "",
            "",
            "abcdefghijklmnopqrstuvwxyz",
            "",
        ];
        // Check for direct objects.
        for (obj, expected) in t.direct_objs.iter().zip(direct_obj_results) {
            assert_eq!(obj.get_unicode_text(), expected);
        }

        // Check indirect references.
        for it in &t.ref_objs {
            assert_eq!(it.get_unicode_text(), "");
        }
    }

    #[test]
    fn pdf_objects_test_get_number() {
        let t = PdfObjectsTest::new();
        let direct_obj_results = [
            0.0, 0.0, 1245.0, 9.00345f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ];
        // Check for direct objects.
        for (obj, expected) in t.direct_objs.iter().zip(direct_obj_results) {
            assert_eq!(obj.get_number(), expected);
        }

        // Check indirect references.
        let indirect_obj_results = [0.0, 1245.0f32, 0.0, 0.0, 0.0, 0.0, 0.0];
        for (obj, expected) in t.ref_objs.iter().zip(indirect_obj_results) {
            assert_eq!(obj.get_number(), expected);
        }
    }

    #[test]
    fn pdf_objects_test_get_integer() {
        let t = PdfObjectsTest::new();
        let direct_obj_results = [0, 1, 1245, 9, 0, 0, 0, 0, 0, 0, 0];
        // Check for direct objects.
        for (obj, expected) in t.direct_objs.iter().zip(direct_obj_results) {
            assert_eq!(obj.get_integer(), expected);
        }

        // Check indirect references.
        let indirect_obj_results = [1, 1245, 0, 0, 0, 0, 0];
        for (obj, expected) in t.ref_objs.iter().zip(indirect_obj_results) {
            assert_eq!(obj.get_integer(), expected);
        }
    }

    #[test]
    fn pdf_objects_test_get_dict() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for (i, obj) in t.direct_objs.iter().enumerate() {
            let expected = match i {
                8 => Some(&t.dict_obj),
                9 => Some(&t.stream_dict_obj),
                _ => None,
            };
            match (obj.get_dict(), expected) {
                (Some(dict), Some(expected)) => assert!(Rc::ptr_eq(&dict, expected)),
                (None, None) => {}
                _ => panic!("GetDict of object {i}"),
            }
        }

        // Check indirect references.
        for (i, obj) in t.ref_objs.iter().enumerate() {
            let expected: Option<Object> = match i {
                5 => Some((&t.dict_obj).into()),
                6 => Some((&t.stream_dict_obj).into()),
                _ => None,
            };
            let dict: Option<Object> = obj.get_dict().map(Object::from);
            assert!(equal(expected.as_ref(), dict.as_ref()));
        }
    }

    #[test]
    fn pdf_objects_test_get_name_for() {
        let t = PdfObjectsTest::new();
        t.dict_obj.set_for("string", string("ium"));
        t.dict_obj.set_for("name", Name::new("Pdf"));

        assert_eq!(t.dict_obj.get_name_for("invalid"), "");
        assert_eq!(t.dict_obj.get_name_for("bool"), "");
        assert_eq!(t.dict_obj.get_name_for("num"), "");
        assert_eq!(t.dict_obj.get_name_for("string"), "");
        assert_eq!(t.dict_obj.get_name_for("name"), "Pdf");

        assert_eq!(t.dict_obj.get_byte_string_for("invalid"), "");
        assert_eq!(t.dict_obj.get_byte_string_for("bool"), "false");
        assert_eq!(t.dict_obj.get_byte_string_for("num"), ".23");
        assert_eq!(t.dict_obj.get_byte_string_for("string"), "ium");
        assert_eq!(t.dict_obj.get_byte_string_for("name"), "Pdf");
    }

    #[test]
    fn pdf_objects_test_get_array() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for (i, obj) in t.direct_objs.iter().enumerate() {
            match obj.as_array() {
                Some(array) => {
                    assert_eq!(i, 7);
                    assert!(Rc::ptr_eq(array, &t.array_obj));
                }
                None => assert_ne!(i, 7),
            }
        }

        // Check indirect references.
        for it in &t.ref_objs {
            assert!(it.as_array().is_none());
        }
    }

    #[test]
    fn pdf_objects_test_clone() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for direct in &t.direct_objs {
            let obj = direct.deep_clone();
            assert!(!obj.ptr_eq(direct));
            assert!(equal(Some(direct), Some(&obj)));
        }

        // Check indirect references.
        for it in &t.ref_objs {
            let obj = it.deep_clone();
            assert!(equal(Some(it), Some(&obj)));
        }
    }

    #[test]
    fn pdf_stream_test_clone_mutation_independence_and_snapshots() {
        // In-memory stream clone stays independent across mutations on both
        // ends.
        const INITIAL: [u8; 3] = *b"abc";
        const REPLACEMENT: [u8; 2] = *b"xy";
        let mem_stream = Stream::from_span(&INITIAL);
        let mem_clone = to_stream(Some(Object::from(&mem_stream).deep_clone())).unwrap();

        mem_stream.take_data(b"xy".to_vec());
        let mut clone_acc = StreamAcc::new(Rc::clone(&mem_clone));
        clone_acc.load_all_data_raw();
        assert_eq!(clone_acc.get_span(), b"abc");

        mem_clone.set_data(b"1");
        let mut orig_acc = StreamAcc::new(Rc::clone(&mem_stream));
        orig_acc.load_all_data_raw();
        assert_eq!(orig_acc.get_size() as usize, REPLACEMENT.len());
        assert_eq!(orig_acc.get_span(), b"xy");

        // Empty and failing non-span streams clone cleanly to empty streams.
        for size in [0, 16] {
            let empty_or_bad = Stream::from_file(
                Rc::new(InvalidSeekableReadStream::new(size)),
                Dictionary::new(),
            );
            let cloned = to_stream(Some(Object::from(&empty_or_bad).deep_clone())).unwrap();
            assert_eq!(cloned.get_raw_size(), 0);
            let mut acc = StreamAcc::new(cloned);
            acc.load_all_data_raw();
            assert!(acc.get_span().is_empty());
        }
    }

    #[test]
    fn pdf_objects_test_get_type() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for (obj, &expected) in t.direct_objs.iter().zip(&t.direct_obj_types) {
            assert_eq!(obj.get_type(), expected);
        }

        // Check indirect references.
        for it in &t.ref_objs {
            assert_eq!(it.get_type(), ObjectType::Reference);
        }
    }

    #[test]
    fn pdf_objects_test_get_direct() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for obj in &t.direct_objs {
            assert!(obj.get_direct().unwrap().ptr_eq(obj));
        }

        // Check indirect references.
        for (obj, &objnum) in t.ref_objs.iter().zip(&t.indirect_obj_nums) {
            assert_eq!(obj.get_direct().unwrap().get_obj_num(), objnum);
        }
    }

    #[test]
    fn pdf_objects_test_set_string() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        let set_values = ["true", "fake", "3.125f", "097", "changed", "", "NewName"];
        let expected = ["true", "false", "3.125", "97", "changed", "", "NewName"];
        for (i, value) in set_values.iter().enumerate() {
            t.direct_objs[i].set_string(&ByteString::from(*value));
            assert_eq!(t.direct_objs[i].get_string(), expected[i]);
        }
    }

    #[test]
    fn pdf_objects_test_is_type_and_as_type() {
        let t = PdfObjectsTest::new();
        // Check for direct objects.
        for (obj, &ty) in t.direct_objs.iter().zip(&t.direct_obj_types) {
            assert_eq!(obj.is_array(), ty == ObjectType::Array);
            assert_eq!(obj.as_array().is_some(), ty == ObjectType::Array);
            assert_eq!(obj.is_boolean(), ty == ObjectType::Boolean);
            assert_eq!(obj.as_boolean().is_some(), ty == ObjectType::Boolean);
            assert_eq!(obj.is_name(), ty == ObjectType::Name);
            assert_eq!(obj.as_name().is_some(), ty == ObjectType::Name);
            assert_eq!(obj.is_number(), ty == ObjectType::Number);
            assert_eq!(obj.as_number().is_some(), ty == ObjectType::Number);
            assert_eq!(obj.is_string(), ty == ObjectType::String);
            assert_eq!(obj.as_string().is_some(), ty == ObjectType::String);
            assert_eq!(obj.is_dictionary(), ty == ObjectType::Dictionary);
            assert_eq!(obj.as_dictionary().is_some(), ty == ObjectType::Dictionary);
            assert_eq!(obj.is_stream(), ty == ObjectType::Stream);
            assert_eq!(obj.as_stream().is_some(), ty == ObjectType::Stream);
            assert_eq!(obj.is_null(), ty == ObjectType::Nullobj);
            assert_eq!(obj.as_null().is_some(), ty == ObjectType::Nullobj);

            assert!(!obj.is_reference());
            assert!(obj.as_reference().is_none());
        }
        // Check indirect references.
        for obj in &t.ref_objs {
            assert!(obj.is_reference());
            assert!(obj.as_reference().is_some());
        }
    }

    #[test]
    fn pdf_objects_test_make_reference_generic() {
        let t = PdfObjectsTest::new();
        let original_obj: Object = Null::new().into();
        original_obj.set_obj_num(42);
        assert!(!original_obj.is_inline());

        let ref_obj = original_obj.make_reference(&t.obj_holder);

        assert_eq!(ref_obj.get_ref_obj_num(), original_obj.get_obj_num());
    }

    #[test]
    fn pdf_objects_test_key_for_cache() {
        let t = PdfObjectsTest::new();
        let mut key_set = BTreeSet::new();

        // Check all direct objects inserted without collision.
        for direct in &t.direct_objs {
            assert!(key_set.insert(direct.key_for_cache()));
        }

        // Check indirect objects inserted without collision.
        for (_, obj) in t.obj_holder.objects() {
            assert!(key_set.insert(obj.unwrap().key_for_cache()));
        }

        // Check all expected objects counted.
        assert_eq!(key_set.len(), 18);
    }

    #[test]
    fn pdf_array_test_get_matrix() {
        let elems: [[f32; 6]; 4] = [
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            [2.3, 4.05, 3.0, -2.0, -3.0, 0.0],
            [0.05, 0.1, 0.56, 0.67, 1.34, 99.9],
        ];
        for elem in elems {
            let arr = Array::new();
            for f in elem {
                arr.append(Number::new_float(f));
            }
            let matrix = Matrix::new(elem[0], elem[1], elem[2], elem[3], elem[4], elem[5]);
            assert_eq!(arr.get_matrix(), matrix);
        }
    }

    #[test]
    fn pdf_array_test_get_rect() {
        let elems: [[f32; 4]; 4] = [
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 2.0, 5.0, 6.0],
            [2.3, 4.05, -3.0, 0.0],
            [0.05, 0.1, 1.34, 99.9],
        ];
        for elem in elems {
            let arr = Array::new();
            for f in elem {
                arr.append(Number::new_float(f));
            }
            let rect = FloatRect::new(elem[0], elem[1], elem[2], elem[3]);
            assert_eq!(arr.get_rect(), rect);
        }
    }

    /// `TestArrayAccessors`
    #[allow(clippy::too_many_arguments)]
    fn test_array_accessors(
        arr: &Array,
        index: usize,
        str_val: &str,
        int_val: i32,
        float_val: f32,
        arr_val: Option<&Rc<Array>>,
        dict_val: Option<&Rc<Dictionary>>,
        stream_val: Option<&Rc<Stream>>,
    ) {
        fn same<T>(a: Option<Rc<T>>, b: Option<&Rc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Rc::ptr_eq(&a, b),
                (None, None) => true,
                _ => false,
            }
        }
        assert_eq!(arr.get_byte_string_at(index), str_val);
        assert_eq!(arr.get_integer_at(index), int_val);
        assert_eq!(arr.get_float_at(index), float_val);
        assert!(same(arr.get_array_at(index), arr_val));
        assert!(same(arr.get_dict_at(index), dict_val));
        assert!(same(arr.get_stream_at(index), stream_val));
    }

    #[test]
    fn pdf_array_test_get_type_at() {
        {
            // Boolean array.
            let vals = [true, false, false, true, true];
            let arr = Array::new();
            for (i, &val) in vals.iter().enumerate() {
                arr.insert_at(i, Boolean::new(val));
            }
            for (i, &val) in vals.iter().enumerate() {
                test_array_accessors(
                    &arr,
                    i,
                    if val { "true" } else { "false" },
                    if val { 1 } else { 0 },
                    0.0,
                    None,
                    None,
                    None,
                );
            }
        }
        {
            // Integer array.
            let vals = [10, 0, -345, 2089345456, -1000000000, 567, 93658767];
            let arr = Array::new();
            for (i, &val) in vals.iter().enumerate() {
                arr.insert_at(i, Number::new_int(val));
            }
            for (i, &val) in vals.iter().enumerate() {
                test_array_accessors(&arr, i, &val.to_string(), val, val as f32, None, None, None);
            }
        }
        {
            // Float array.
            let vals: [f32; 10] = [
                0.0, 0.0, 10.0, 10.0, 0.0345, 897.34, -2.5, -1.0, -345.0, -0.0,
            ];
            let arr = Array::new();
            for (i, &val) in vals.iter().enumerate() {
                arr.insert_at(i, Number::new_float(val));
            }
            let expected_str = [
                "0", "0", "10", "10", ".0345", "897.34", "-2.5", "-1", "-345", "0",
            ];
            for (i, &val) in vals.iter().enumerate() {
                test_array_accessors(&arr, i, expected_str[i], val as i32, val, None, None, None);
            }
        }
        {
            // String and name array
            let vals = [
                "this",
                "adsde$%^",
                "\r\t",
                "\"012",
                ".",
                "EYREW",
                "It is a joke :)",
            ];
            let string_array = Array::new();
            let name_array = Array::new();
            for (i, &val) in vals.iter().enumerate() {
                string_array.insert_at(i, string(val));
                name_array.insert_at(i, Name::new(val));
            }
            for (i, &val) in vals.iter().enumerate() {
                test_array_accessors(&string_array, i, val, 0, 0.0, None, None, None);
                test_array_accessors(&name_array, i, val, 0, 0.0, None, None, None);
            }
        }
        {
            // Null element array.
            let arr = Array::new();
            for i in 0..3 {
                arr.insert_at(i, Null::new());
            }
            for i in 0..3 {
                test_array_accessors(&arr, i, "", 0, 0.0, None, None, None);
            }
        }
        {
            // Array of array.
            let arr = Array::new();
            let mut vals = Vec::new();
            for _ in 0..3 {
                let val = Array::new();
                arr.append(&val);
                for j in 0..3 {
                    val.insert_at(j, Number::new_int(j as i32 + 100));
                }
                vals.push(val);
            }
            for (i, val) in vals.iter().enumerate() {
                test_array_accessors(&arr, i, "", 0, 0.0, Some(val), None, None);
            }
        }
        {
            // Dictionary array.
            let arr = Array::new();
            let mut vals = Vec::new();
            for _ in 0..3 {
                let val = Dictionary::new();
                arr.append(&val);
                for j in 0..3 {
                    val.set_for(format!("key{j}"), Number::new_int(j + 200));
                }
                vals.push(val);
            }
            for (i, val) in vals.iter().enumerate() {
                test_array_accessors(&arr, i, "", 0, 0.0, None, Some(val), None);
            }
        }
        {
            // Stream array.
            let object_holder = IndirectObjectHolder::new();
            let arr = Array::new();
            let mut vals = Vec::new();
            let mut stream_vals = Vec::new();
            for _ in 0..3 {
                let val = Dictionary::new();
                for j in 0..3 {
                    val.set_for(format!("key{j}"), Number::new_int(j + 200));
                }
                const CONTENTS: &[u8] = b"content: this is a stream\0";
                let stream_val = Stream::from_data(CONTENTS.to_vec(), Rc::clone(&val));
                object_holder.add_indirect_object(&stream_val);
                arr.append(Reference::new(
                    Some(&object_holder),
                    stream_val.get_obj_num(),
                ));
                vals.push(val);
                stream_vals.push(stream_val);
            }
            for i in 0..3 {
                test_array_accessors(
                    &arr,
                    i,
                    "",
                    0,
                    0.0,
                    None,
                    Some(&vals[i]),
                    Some(&stream_vals[i]),
                );
            }
        }
        {
            // Mixed array.
            let object_holder = IndirectObjectHolder::new();
            let arr = Array::new();
            arr.insert_at(0, Boolean::new(true));
            arr.insert_at(1, Boolean::new(false));
            arr.insert_at(2, Number::new_int(0));
            arr.insert_at(3, Number::new_int(-1234));
            arr.insert_at(4, Number::new_float(2345.0));
            arr.insert_at(5, Number::new_float(0.05));
            arr.insert_at(6, string(""));
            arr.insert_at(7, string("It is a test!"));
            arr.insert_at(8, Name::new("NAME"));
            arr.insert_at(9, Name::new("test"));
            arr.insert_at(10, Null::new());

            let arr_val = Array::new();
            arr.insert_at(11, &arr_val);
            arr_val.append(Number::new_int(1));
            arr_val.append(Number::new_int(2));

            let dict_val = Dictionary::new();
            arr.insert_at(12, &dict_val);
            dict_val.set_for("key1", string("Linda"));
            dict_val.set_for("key2", string("Zoe"));

            let stream_dict = Dictionary::new();
            stream_dict.set_for("key1", string("John"));
            stream_dict.set_for("key2", string("King"));
            const DATA: &[u8] = b"A stream for test\0";
            let stream_val = Stream::from_data(DATA.to_vec(), Rc::clone(&stream_dict));
            object_holder.add_indirect_object(&stream_val);
            arr.insert_at(
                13,
                Reference::new(Some(&object_holder), stream_val.get_obj_num()),
            );
            let expected_str = [
                "true",
                "false",
                "0",
                "-1234",
                "2345",
                ".05",
                "",
                "It is a test!",
                "NAME",
                "test",
                "",
                "",
                "",
                "",
            ];
            let expected_int = [1, 0, 0, -1234, 2345, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let expected_float: [f32; 14] = [
                0.0, 0.0, 0.0, -1234.0, 2345.0, 0.05, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ];
            for i in 0..arr.size() {
                assert_eq!(arr.get_byte_string_at(i), expected_str[i]);
                assert_eq!(arr.get_integer_at(i), expected_int[i]);
                assert_eq!(arr.get_float_at(i), expected_float[i]);
                if i == 11 {
                    assert!(Rc::ptr_eq(&arr.get_array_at(i).unwrap(), &arr_val));
                } else {
                    assert!(arr.get_array_at(i).is_none());
                }
                if i == 13 {
                    assert!(Rc::ptr_eq(&arr.get_dict_at(i).unwrap(), &stream_dict));
                    assert!(Rc::ptr_eq(&arr.get_stream_at(i).unwrap(), &stream_val));
                } else {
                    assert!(arr.get_stream_at(i).is_none());
                    if i == 12 {
                        assert!(Rc::ptr_eq(&arr.get_dict_at(i).unwrap(), &dict_val));
                    } else {
                        assert!(arr.get_dict_at(i).is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn pdf_array_test_add_number() {
        let vals: [f32; 8] = [1.0, -1.0, 0.0, 0.456734, 12345.54321, 0.5, 1000.0, 0.000045];
        let arr = Array::new();
        for &val in &vals {
            arr.append(Number::new_float(val));
        }
        for (i, &val) in vals.iter().enumerate() {
            assert_eq!(arr.get_object_at(i).unwrap().get_type(), ObjectType::Number);
            assert_eq!(arr.get_object_at(i).unwrap().get_number(), val);
        }
    }

    #[test]
    fn pdf_array_test_add_integer() {
        let vals = [0, 1, 934435456, 876, 10000, -1, -24354656, -100];
        let arr = Array::new();
        for &val in &vals {
            arr.append(Number::new_int(val));
        }
        for (i, &val) in vals.iter().enumerate() {
            assert_eq!(arr.get_object_at(i).unwrap().get_type(), ObjectType::Number);
            assert_eq!(arr.get_object_at(i).unwrap().get_number(), val as f32);
        }
    }

    #[test]
    fn pdf_array_test_add_string_and_name() {
        let vals = [
            "",
            "a",
            "ehjhRIOYTTFdfcdnv",
            "122323",
            "$#%^&**",
            " ",
            "This is a test.\r\n",
        ];
        let string_array = Array::new();
        let name_array = Array::new();
        for &val in &vals {
            string_array.append(string(val));
            name_array.append(Name::new(val));
        }
        for (i, &val) in vals.iter().enumerate() {
            let string_obj = string_array.get_object_at(i).unwrap();
            assert_eq!(string_obj.get_type(), ObjectType::String);
            assert_eq!(string_obj.get_string(), val);
            let name_obj = name_array.get_object_at(i).unwrap();
            assert_eq!(name_obj.get_type(), ObjectType::Name);
            assert_eq!(name_obj.get_string(), val);
        }
    }

    #[test]
    fn pdf_array_test_add_reference_and_get_object_at() {
        let holder = IndirectObjectHolder::new();
        let indirect_objs: [Object; 6] = [
            Boolean::new(true).into(),
            Number::new_int(-1234).into(),
            Number::new_float(2345.089).into(),
            string("Adsfdsf 343434 %&&*\n").into(),
            Name::new("Title:").into(),
            Null::new().into(),
        ];
        let obj_nums: [u32; 6] = [2, 4, 7, 2345, 799887, 1];
        let arr = Array::new();
        let arr1 = Array::new();
        // Create two arrays of references by different AddReference() APIs.
        for (obj, &obj_num) in indirect_objs.iter().zip(&obj_nums) {
            assert!(
                holder.replace_indirect_object_if_higher_generation(obj_num, Some(obj.clone()))
            );
            arr.append(Reference::new(Some(&holder), obj_num));
            arr1.append(Reference::new(Some(&holder), obj.get_obj_num()));
        }
        // Check indirect objects.
        for (obj, &obj_num) in indirect_objs.iter().zip(&obj_nums) {
            assert!(
                holder
                    .get_or_parse_indirect_object(obj_num)
                    .unwrap()
                    .ptr_eq(obj)
            );
        }
        // Check arrays.
        assert_eq!(arr.size(), arr1.size());
        for (i, obj) in indirect_objs.iter().enumerate() {
            for arr in [&arr, &arr1] {
                let element = arr.get_object_at(i).unwrap();
                assert_eq!(element.get_type(), ObjectType::Reference);
                assert!(element.get_direct().unwrap().ptr_eq(obj));
                assert!(arr.get_direct_object_at(i).unwrap().ptr_eq(obj));
            }
        }
    }

    #[test]
    fn pdf_array_test_clone_direct_object() {
        let objects_holder = IndirectObjectHolder::new();
        let array = Array::new();
        array.append(Reference::new(Some(&objects_holder), 1234));
        assert_eq!(array.size(), 1);
        let obj = array.get_object_at(0).unwrap();
        assert!(obj.is_reference());

        let cloned_array_object = Object::from(&array).clone_direct_object().unwrap();
        assert!(cloned_array_object.is_array());

        let cloned_array = to_array(Some(cloned_array_object)).unwrap();
        assert_eq!(cloned_array.size(), 0);
        assert!(cloned_array.get_object_at(0).is_none());
    }

    #[test]
    fn pdf_array_test_convert_indirect() {
        let objects_holder = IndirectObjectHolder::new();
        let array = Array::new();
        let obj: Object = Number::new_int(42).into();
        array.append(obj.clone());
        array.convert_to_indirect_object_at(0, &objects_holder);
        let reference = array.get_object_at(0).unwrap();
        let num = array.get_direct_object_at(0).unwrap();
        assert!(reference.is_reference());
        assert!(num.is_number());
        assert!(!obj.ptr_eq(&reference));
        assert!(obj.ptr_eq(&num));
        assert_eq!(array.get_integer_at(0), 42);
    }

    #[test]
    fn pdf_stream_test_set_data() {
        let data = vec![0u8; 100];
        let stream = Stream::from_data(data.clone(), Dictionary::new());
        assert_eq!(
            stream.get_dict().get_integer_for("Length"),
            data.len() as i32
        );

        stream
            .get_dict()
            .set_for("Filter", PdfString::from_wide("SomeFilter"));
        stream
            .get_dict()
            .set_for("DecodeParms", PdfString::from_wide("SomeParams"));

        let new_data = vec![0u8; data.len() * 2];
        stream.set_data(&new_data);

        // The "Length" field should be updated for new data size.
        assert_eq!(
            stream.get_dict().get_integer_for("Length"),
            new_data.len() as i32
        );

        // The "Filter" and "DecodeParms" fields should not be changed.
        assert_eq!(
            stream.get_dict().get_unicode_text_for("Filter"),
            "SomeFilter"
        );
        assert_eq!(
            stream.get_dict().get_unicode_text_for("DecodeParms"),
            "SomeParams"
        );
    }

    #[test]
    fn pdf_stream_test_set_data_and_remove_filter() {
        let data = vec![0u8; 100];
        let stream = Stream::from_data(data.clone(), Dictionary::new());
        assert_eq!(
            stream.get_dict().get_integer_for("Length"),
            data.len() as i32
        );

        stream
            .get_dict()
            .set_for("Filter", PdfString::from_wide("SomeFilter"));
        stream
            .get_dict()
            .set_for("DecodeParms", PdfString::from_wide("SomeParams"));

        let new_data = vec![0u8; data.len() * 2];
        stream.set_data_and_remove_filter(&new_data);
        // The "Length" field should be updated for new data size.
        assert_eq!(
            stream.get_dict().get_integer_for("Length"),
            new_data.len() as i32
        );

        // The "Filter" and "DecodeParms" should be removed.
        assert!(!stream.get_dict().key_exist("Filter"));
        assert!(!stream.get_dict().key_exist("DecodeParms"));
    }

    #[test]
    fn pdf_stream_test_length_in_dictionary_on_create() {
        const BUF_SIZE: usize = 100;
        // The length field should be created on stream create.
        {
            let stream = Stream::from_data(vec![0u8; BUF_SIZE], Dictionary::new());
            assert_eq!(stream.get_dict().get_integer_for("Length"), BUF_SIZE as i32);
        }
        // The length field should be corrected on stream create.
        {
            let dict = Dictionary::new();
            dict.set_for("Length", Number::new_int(30000));
            let stream = Stream::from_data(vec![0u8; BUF_SIZE], dict);
            assert_eq!(stream.get_dict().get_integer_for("Length"), BUF_SIZE as i32);
        }
    }

    #[test]
    fn pdf_dictionary_test_clone_direct_object() {
        let objects_holder = IndirectObjectHolder::new();
        let dict = Dictionary::new();
        dict.set_for("foo", Reference::new(Some(&objects_holder), 1234));
        assert_eq!(dict.size(), 1);
        let obj = dict.get_object_for("foo").unwrap();
        assert!(obj.is_reference());

        let cloned_dict_object = Object::from(&dict).clone_direct_object().unwrap();
        assert!(cloned_dict_object.is_dictionary());

        let cloned_dict = to_dictionary(Some(cloned_dict_object)).unwrap();
        assert_eq!(cloned_dict.size(), 0);
        assert!(cloned_dict.get_object_for("foo").is_none());
    }

    #[test]
    fn pdf_object_test_clone_check_loop() {
        {
            // Create a dictionary/array pair with a reference loop.
            let arr_obj = Array::new();
            let dict_obj = Dictionary::new();
            arr_obj.insert_at(0, &dict_obj);
            dict_obj.set_for("arr", &arr_obj);
            // Clone this object to see whether stack overflow will be
            // triggered.
            let cloned_array = to_array(Some(Object::from(&arr_obj).deep_clone())).unwrap();
            // Cloned object should be the same as the original.
            assert_eq!(cloned_array.size(), 1);
            let cloned_dict = cloned_array.get_object_at(0).unwrap();
            assert!(cloned_dict.is_dictionary());
            // Recursively referenced object is not cloned.
            assert!(
                cloned_dict
                    .as_dictionary()
                    .unwrap()
                    .get_object_for("arr")
                    .is_none()
            );
            dict_obj.remove_for("arr"); // Break deliberate cycle for cleanup.
        }
        {
            let objects_holder = IndirectObjectHolder::new();
            // Create an object with a reference loop.
            let dict_obj = Dictionary::new();
            objects_holder.add_indirect_object(&dict_obj);
            let arr_obj = Array::new();
            arr_obj.insert_at(
                0,
                Reference::new(Some(&objects_holder), dict_obj.get_obj_num()),
            );
            let elem0 = arr_obj.get_object_at(0).unwrap();
            dict_obj.set_for("arr", arr_obj);
            assert_eq!(dict_obj.get_obj_num(), 1);
            assert!(elem0.is_reference());
            assert_eq!(elem0.as_reference().unwrap().get_ref_obj_num(), 1);
            assert!(
                elem0
                    .as_reference()
                    .unwrap()
                    .get_direct()
                    .unwrap()
                    .ptr_eq(&Object::from(&dict_obj))
            );

            // Clone this object to see whether stack overflow will be
            // triggered.
            let cloned_dict = to_dictionary(Object::from(&dict_obj).clone_direct_object()).unwrap();
            // Cloned object should be the same as the original.
            let cloned_arr = cloned_dict.get_object_for("arr").unwrap();
            assert!(cloned_arr.is_array());
            assert_eq!(cloned_arr.as_array().unwrap().size(), 0);
            // Recursively referenced object is not cloned.
            assert!(cloned_arr.as_array().unwrap().get_object_at(0).is_none());
            dict_obj.remove_for("arr"); // Break deliberate cycle for cleanup.
        }
    }

    #[test]
    fn pdf_dictionary_test_convert_indirect() {
        let objects_holder = IndirectObjectHolder::new();
        let dict = Dictionary::new();
        let obj: Object = Number::new_int(42).into();
        dict.set_for("clams", obj.clone());
        dict.convert_to_indirect_object_for("clams", &objects_holder);
        let reference = dict.get_object_for("clams").unwrap();
        let num = dict.get_direct_object_for("clams").unwrap();
        assert!(reference.is_reference());
        assert!(num.is_number());
        assert!(!obj.ptr_eq(&reference));
        assert!(obj.ptr_eq(&num));
        assert_eq!(dict.get_integer_for("clams"), 42);
    }

    #[test]
    fn pdf_dictionary_test_extract_object_on_remove() {
        let dict = Dictionary::new();
        let obj: Object = Number::new_int(42).into();
        dict.set_for("child", obj.clone());
        let extracted_object = dict.remove_for("child");
        assert!(extracted_object.unwrap().ptr_eq(&obj));

        let extracted_object = dict.remove_for("non_exists_object");
        assert!(extracted_object.is_none());
    }

    #[test]
    fn pdf_refernce_test_make_reference_to_reference() {
        let obj_holder = IndirectObjectHolder::new();
        let original_ref = Reference::new(Some(&obj_holder), 42);
        original_ref.set_obj_num(1952);
        assert!(!original_ref.is_inline());

        let ref_obj = Object::from(&original_ref).make_reference(&obj_holder);

        // We do not allow reference to reference.
        // New reference should have same RefObjNum.
        assert_eq!(ref_obj.get_ref_obj_num(), original_ref.get_ref_obj_num());
    }

    // cpdf_number_unittest.cpp tests `WriteTo`, which writes a space and
    // then `GetString`. `WriteTo` is not ported; the same cases are checked
    // on `get_string`.

    #[test]
    fn cpdf_number_write_to_float() {
        assert_eq!(Number::new_float(0.0).get_string(), "0");
        assert_eq!(Number::new_float(1.0).get_string(), "1");
        assert_eq!(Number::new_float(-7.5).get_string(), "-7.5");
        // `number` cannot be represented as a float without losing
        // precision.
        assert_eq!(Number::new_float(38.895285).get_string(), "38.895287");
        assert_eq!(Number::new_float(-77.037232).get_string(), "-77.03723");
        assert_eq!(
            Number::new_float(f32::MAX).get_string(),
            "340282350000000000000000000000000000000"
        );
        assert_eq!(
            Number::new_float(f32::MIN_POSITIVE).get_string(),
            ".000000000000000000000000000000000000011754944"
        );
    }

    #[test]
    fn cpdf_number_write_to_int() {
        assert_eq!(Number::new_int(0).get_string(), "0");
        assert_eq!(Number::new_int(1).get_string(), "1");
        assert_eq!(Number::new_int(-99).get_string(), "-99");
        assert_eq!(Number::new_int(1234).get_string(), "1234");
        assert_eq!(Number::new_int(-54321).get_string(), "-54321");
        assert_eq!(Number::new_int(i32::MAX).get_string(), "2147483647");
        assert_eq!(Number::new_int(i32::MIN).get_string(), "-2147483648");
    }

    #[test]
    fn cpdf_number_write_to_overflow_int_string() {
        {
            let number = Number::from_string(b"9223372036854775807");
            assert!(!number.is_integer());
            assert_eq!(number.get_string(), "9223372000000000000");

            // Re-parsing the serialized representation preserves the same
            // float value.
            let reparsed = Number::from_string(number.get_string().as_bytes());
            assert!(!reparsed.is_integer());
            assert_eq!(number.get_number(), reparsed.get_number());
        }
        {
            let number = Number::from_string(b"-9223372036854775808");
            assert!(!number.is_integer());
            assert_eq!(number.get_string(), "-9223372000000000000");
        }
        {
            // Round-trip FLT_MAX serialized without a decimal point.
            let number = Number::new_float(f32::MAX);
            let reparsed = Number::from_string(number.get_string().as_bytes());
            assert!(!reparsed.is_integer());
            assert_eq!(reparsed.get_number(), f32::MAX);
        }
        {
            // Round-trip -FLT_MAX serialized without a decimal point.
            let number = Number::new_float(f32::MIN);
            let reparsed = Number::from_string(number.get_string().as_bytes());
            assert!(!reparsed.is_integer());
            assert_eq!(reparsed.get_number(), f32::MIN);
        }
        {
            // Integer strings exceeding float range serialize clamped to
            // +/-FLT_MAX.
            let number = Number::from_string(b"999999999999999999999999999999999999999");
            assert!(!number.is_integer());
            assert_eq!(
                number.get_string(),
                "340282350000000000000000000000000000000"
            );
        }
        {
            let number = Number::from_string(b"-999999999999999999999999999999999999999");
            assert!(!number.is_integer());
            assert_eq!(
                number.get_string(),
                "-340282350000000000000000000000000000000"
            );
        }
    }
}
