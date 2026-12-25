//----------------------------------------------------------------------------
// Anti-Grain Geometry - Version 2.3
// Copyright (C) 2002-2005 Maxim Shemanarev (http://www.antigrain.com)
//
// Permission to copy, use, modify, sell and distribute this software
// is granted provided this copyright notice appears in all copies.
// This software is provided "as is" without express or implied
// warranty, and with no claim as to its suitability for any purpose.
//
//----------------------------------------------------------------------------
// Contact: mcseem@antigrain.com
//          mcseemagg@yahoo.com
//          http://www.antigrain.com
//----------------------------------------------------------------------------
//
// Ported from PDFium: third_party/agg23/agg_array.h

use core::ops::{Index, IndexMut};

/// `pod_array`: a block of `capacity` elements of which the first `size` are
/// in use. The storage is zeroed when it is allocated, as `FX_Alloc` does.
#[derive(Debug, Default)]
pub struct PodArray<T> {
    size: u32,
    /// `m_array`; its length is `m_capacity`.
    array: Vec<T>,
}

impl<T: Copy + Default> PodArray<T> {
    /// `pod_array::pod_array()`
    pub const fn new() -> Self {
        Self {
            size: 0,
            array: Vec::new(),
        }
    }

    /// `pod_array::pod_array(unsigned cap, unsigned extra_tail)`
    pub fn with_capacity(cap: u32, extra_tail: u32) -> Self {
        Self {
            size: 0,
            array: vec![T::default(); cap.wrapping_add(extra_tail) as usize],
        }
    }

    /// `pod_array::capacity(unsigned cap, unsigned extra_tail)`: empties the
    /// array and makes room for `cap + extra_tail` elements. The elements are
    /// only zeroed when the storage had to grow.
    pub fn set_capacity(&mut self, cap: u32, extra_tail: u32) {
        self.size = 0;
        let full_cap = cap.wrapping_add(extra_tail);
        if full_cap < cap {
            self.array = Vec::new();
        } else if full_cap as usize > self.array.len() {
            self.array = vec![T::default(); full_cap as usize];
        }
    }

    /// `pod_array::capacity()`
    pub fn capacity(&self) -> u32 {
        self.array.len() as u32
    }

    /// `pod_array::allocate`
    pub fn allocate(&mut self, size: u32, extra_tail: u32) {
        self.set_capacity(size, extra_tail);
        self.size = size;
    }

    /// `pod_array::resize`: as in the original, growing keeps the old
    /// elements but changes neither the size nor the recorded capacity
    /// (here the storage does grow, so that it can be reached), and
    /// shrinking only lowers the size.
    pub fn resize(&mut self, new_size: u32) {
        if new_size > self.size {
            if new_size as usize > self.array.len() {
                self.array.resize(new_size as usize, T::default());
            }
        } else {
            self.size = new_size;
        }
    }

    /// `pod_array::zero`
    pub fn zero(&mut self) {
        let size = self.size as usize;
        if let Some(used) = self.array.get_mut(..size) {
            used.fill(T::default());
        }
    }

    /// `pod_array::add`: appends within the capacity. Beyond it the original
    /// writes out of bounds; here the value is dropped.
    pub fn add(&mut self, v: T) {
        if let Some(slot) = self.array.get_mut(self.size as usize) {
            *slot = v;
            self.size += 1;
        }
    }

    /// `pod_array::inc_size`
    pub fn inc_size(&mut self, size: u32) {
        self.size = self.size.wrapping_add(size);
    }

    /// `pod_array::size`
    pub fn size(&self) -> u32 {
        self.size
    }

    /// `pod_array::byte_size`
    pub fn byte_size(&self) -> u32 {
        self.size.wrapping_mul(core::mem::size_of::<T>() as u32)
    }

    /// `pod_array::at`, without the undefined behaviour out of range.
    pub fn get(&self, i: u32) -> Option<&T> {
        self.array.get(i as usize)
    }

    /// `pod_array::at`, without the undefined behaviour out of range.
    pub fn get_mut(&mut self, i: u32) -> Option<&mut T> {
        self.array.get_mut(i as usize)
    }

    /// `pod_array::value_at`; the default value out of range.
    pub fn value_at(&self, i: u32) -> T {
        self.array.get(i as usize).copied().unwrap_or_default()
    }

    /// `pod_array::data`: the whole storage, `capacity()` elements.
    pub fn data(&self) -> &[T] {
        &self.array
    }

    /// `pod_array::data`: the whole storage, `capacity()` elements.
    pub fn data_mut(&mut self) -> &mut [T] {
        &mut self.array
    }

    /// `pod_array::remove_all`
    pub fn remove_all(&mut self) {
        self.size = 0;
    }

    /// `pod_array::cut_at`
    pub fn cut_at(&mut self, num: u32) {
        if num < self.size {
            self.size = num;
        }
    }
}

impl<T: Copy + Default> Clone for PodArray<T> {
    /// `pod_array::pod_array(const pod_array<T>&)`
    fn clone(&self) -> Self {
        Self {
            size: self.size,
            array: self.array.clone(),
        }
    }

    /// `pod_array::operator=`
    fn clone_from(&mut self, v: &Self) {
        self.allocate(v.size, 0);
        let n = (v.size as usize).min(v.array.len()).min(self.array.len());
        self.array[..n].copy_from_slice(&v.array[..n]);
    }
}

/// `pod_array::operator[]`. Panics out of the capacity, where the original is
/// undefined; `get` does not.
impl<T> Index<u32> for PodArray<T> {
    type Output = T;

    fn index(&self, i: u32) -> &T {
        &self.array[i as usize]
    }
}

impl<T> IndexMut<u32> for PodArray<T> {
    fn index_mut(&mut self, i: u32) -> &mut T {
        &mut self.array[i as usize]
    }
}

/// `pod_deque`: a growing sequence kept in blocks of `1 << S` elements, so
/// that elements never move. Blocks are zeroed when allocated and kept, with
/// what they hold, when the deque is emptied.
#[derive(Debug)]
pub struct PodDeque<T, const S: u32 = 6> {
    size: u32,
    /// `m_blocks`; its length is `m_num_blocks`.
    blocks: Vec<Vec<T>>,
    block_ptr_inc: u32,
}

impl<T, const S: u32> PodDeque<T, S> {
    /// `pod_deque::block_shift`
    pub const BLOCK_SHIFT: u32 = S;
    /// `pod_deque::block_size`
    pub const BLOCK_SIZE: u32 = 1 << S;
    /// `pod_deque::block_mask`
    pub const BLOCK_MASK: u32 = Self::BLOCK_SIZE - 1;
}

impl<T: Copy + Default, const S: u32> Default for PodDeque<T, S> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + Default, const S: u32> PodDeque<T, S> {
    /// `pod_deque::pod_deque()`
    pub const fn new() -> Self {
        Self {
            size: 0,
            blocks: Vec::new(),
            block_ptr_inc: Self::BLOCK_SIZE,
        }
    }

    /// `pod_deque::pod_deque(unsigned block_ptr_inc)`
    pub const fn with_block_ptr_inc(block_ptr_inc: u32) -> Self {
        Self {
            size: 0,
            blocks: Vec::new(),
            block_ptr_inc,
        }
    }

    /// `pod_deque::remove_all`
    pub fn remove_all(&mut self) {
        self.size = 0;
    }

    /// `pod_deque::free_all`
    pub fn free_all(&mut self) {
        self.free_tail(0);
    }

    /// `pod_deque::free_tail`
    pub fn free_tail(&mut self, size: u32) {
        if size < self.size {
            let nb = (size.wrapping_add(Self::BLOCK_MASK) >> Self::BLOCK_SHIFT) as usize;
            self.blocks.truncate(nb);
            self.size = size;
        }
    }

    /// `pod_deque::add`
    pub fn add(&mut self, val: T) {
        *self.data_ptr() = val;
        self.size += 1;
    }

    /// `pod_deque::modify_last`
    pub fn modify_last(&mut self, val: T) {
        self.remove_last();
        self.add(val);
    }

    /// `pod_deque::remove_last`
    pub fn remove_last(&mut self) {
        if self.size != 0 {
            self.size -= 1;
        }
    }

    /// `pod_deque::allocate_continuous_block`: reserves `num_elements`
    /// elements that lie in one block and returns the index of the first, or
    /// `None` (-1 in the original) when a block is too small for them.
    pub fn allocate_continuous_block(&mut self, num_elements: u32) -> Option<u32> {
        if num_elements < Self::BLOCK_SIZE {
            self.data_ptr();
            let rest = Self::BLOCK_SIZE - (self.size & Self::BLOCK_MASK);
            if num_elements <= rest {
                let index = self.size;
                self.size += num_elements;
                return Some(index);
            }
            self.size += rest;
            self.data_ptr();
            let index = self.size;
            self.size += num_elements;
            return Some(index);
        }
        None
    }

    /// `pod_deque::add_array`
    pub fn add_array(&mut self, ptr: &[T]) {
        for &v in ptr {
            self.add(v);
        }
    }

    /// `pod_deque::add_data`: the `DataAccessor` of the original is an
    /// iterator here.
    pub fn add_data<I: IntoIterator<Item = T>>(&mut self, data: I) {
        for v in data {
            self.add(v);
        }
    }

    /// `pod_deque::cut_at`
    pub fn cut_at(&mut self, size: u32) {
        if size < self.size {
            self.size = size;
        }
    }

    /// `pod_deque::size`
    pub fn size(&self) -> u32 {
        self.size
    }

    /// `pod_deque::at`, without the undefined behaviour out of range: any
    /// element of an allocated block can be read, also past `size()`.
    pub fn get(&self, i: u32) -> Option<&T> {
        self.blocks
            .get((i >> Self::BLOCK_SHIFT) as usize)?
            .get((i & Self::BLOCK_MASK) as usize)
    }

    /// `pod_deque::at`, without the undefined behaviour out of range.
    pub fn get_mut(&mut self, i: u32) -> Option<&mut T> {
        self.blocks
            .get_mut((i >> Self::BLOCK_SHIFT) as usize)?
            .get_mut((i & Self::BLOCK_MASK) as usize)
    }

    /// `pod_deque::value_at`; the default value out of range.
    pub fn value_at(&self, i: u32) -> T {
        self.get(i).copied().unwrap_or_default()
    }

    /// `pod_deque::curr`
    pub fn curr(&self, idx: u32) -> T {
        self.value_at(idx)
    }

    /// `pod_deque::prev`: the element before `idx`, going round. The default
    /// value for an empty deque, where the original divides by zero.
    pub fn prev(&self, idx: u32) -> T {
        match self.prev_index(idx) {
            Some(i) => self.value_at(i),
            None => T::default(),
        }
    }

    /// `pod_deque::next`: the element after `idx`, going round. The default
    /// value for an empty deque, where the original divides by zero.
    pub fn next(&self, idx: u32) -> T {
        match self.next_index(idx) {
            Some(i) => self.value_at(i),
            None => T::default(),
        }
    }

    /// The index `pod_deque::prev` reads: `(idx + size - 1) % size`.
    pub fn prev_index(&self, idx: u32) -> Option<u32> {
        idx.wrapping_add(self.size)
            .wrapping_sub(1)
            .checked_rem(self.size)
    }

    /// The index `pod_deque::next` reads: `(idx + 1) % size`.
    pub fn next_index(&self, idx: u32) -> Option<u32> {
        idx.wrapping_add(1).checked_rem(self.size)
    }

    /// `pod_deque::last`; the default value for an empty deque.
    pub fn last(&self) -> T {
        self.value_at(self.size.wrapping_sub(1))
    }

    /// `pod_deque::byte_size`
    pub fn byte_size(&self) -> u32 {
        self.size.wrapping_mul(core::mem::size_of::<T>() as u32)
    }

    /// `pod_deque::block`
    pub fn block(&self, nb: u32) -> Option<&[T]> {
        self.blocks.get(nb as usize).map(Vec::as_slice)
    }

    /// The elements in use, in order.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.blocks.iter().flatten().take(self.size as usize)
    }

    /// `pod_deque::allocate_block`
    fn allocate_block(&mut self) {
        if self.blocks.len() == self.blocks.capacity() {
            // The original grows its table of block pointers by
            // `m_block_ptr_inc` entries at a time.
            self.blocks
                .reserve_exact(self.block_ptr_inc.max(1) as usize);
        }
        self.blocks
            .push(vec![T::default(); Self::BLOCK_SIZE as usize]);
    }

    /// `pod_deque::data_ptr`: the slot the next element goes to.
    fn data_ptr(&mut self) -> &mut T {
        let nb = (self.size >> Self::BLOCK_SHIFT) as usize;
        // The original allocates one block, which is always enough because
        // the size only grows by steps that stay within the next block.
        while nb >= self.blocks.len() {
            self.allocate_block();
        }
        &mut self.blocks[nb][(self.size & Self::BLOCK_MASK) as usize]
    }
}

impl<T: Copy + Default, const S: u32> Clone for PodDeque<T, S> {
    /// `pod_deque::pod_deque(const pod_deque<T, S>&)`
    fn clone(&self) -> Self {
        Self {
            size: self.size,
            blocks: self.blocks.clone(),
            block_ptr_inc: self.block_ptr_inc,
        }
    }

    /// `pod_deque::operator=`: the blocks this deque has beyond those of `v`
    /// are kept.
    fn clone_from(&mut self, v: &Self) {
        while self.blocks.len() < v.blocks.len() {
            self.allocate_block();
        }
        for (dst, src) in self.blocks.iter_mut().zip(&v.blocks) {
            dst.copy_from_slice(src);
        }
        self.size = v.size;
    }
}

/// `pod_deque::operator[]`. Panics outside the allocated blocks, where the
/// original is undefined; `get` and `value_at` do not.
impl<T, const S: u32> Index<u32> for PodDeque<T, S> {
    type Output = T;

    fn index(&self, i: u32) -> &T {
        &self.blocks[(i >> S) as usize][(i & ((1 << S) - 1)) as usize]
    }
}

impl<T, const S: u32> IndexMut<u32> for PodDeque<T, S> {
    fn index_mut(&mut self, i: u32) -> &mut T {
        &mut self.blocks[(i >> S) as usize][(i & ((1 << S) - 1)) as usize]
    }
}

/// What `pod_allocator::allocate` hands out: the original returns a pointer
/// into one of its blocks, this names the same bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PodAllocation {
    /// The block the bytes are in.
    pub block: u32,
    /// Where in the block they start.
    pub offset: u32,
    /// How many there are.
    pub size: u32,
}

/// `pod_allocator`: hands out pieces of large zeroed blocks, which are all
/// freed together.
#[derive(Debug)]
pub struct PodAllocator {
    block_size: u32,
    block_ptr_inc: u32,
    /// `m_blocks`; its length is `m_num_blocks`.
    blocks: Vec<Vec<u8>>,
    /// `m_buf_ptr`, as an offset into the last block.
    buf_ptr: u32,
    rest: u32,
}

impl PodAllocator {
    /// The default of `block_ptr_inc` in `pod_allocator::pod_allocator`.
    pub const DEFAULT_BLOCK_PTR_INC: u32 = 256 - 8;

    /// `pod_allocator::pod_allocator`
    pub const fn new(block_size: u32, block_ptr_inc: u32) -> Self {
        Self {
            block_size,
            block_ptr_inc,
            blocks: Vec::new(),
            buf_ptr: 0,
            rest: 0,
        }
    }

    /// `pod_allocator::remove_all`
    pub fn remove_all(&mut self) {
        self.blocks = Vec::new();
        self.buf_ptr = 0;
        self.rest = 0;
    }

    /// `pod_allocator::allocate`: `size` bytes, or `None` (null) for none.
    /// The original aligns the address of the bytes; a block starts at an
    /// aligned address, so this aligns the offset in the block.
    pub fn allocate(&mut self, size: u32, alignment: u32) -> Option<PodAllocation> {
        let mut size = size;
        loop {
            if size == 0 {
                return None;
            }
            if size <= self.rest {
                let mut ptr = self.buf_ptr;
                if alignment > 1 {
                    let align = (alignment - ptr % alignment) % alignment;
                    size = size.checked_add(align)?;
                    ptr += align;
                    if size <= self.rest {
                        self.rest -= size;
                        self.buf_ptr += size;
                        return Some(self.allocation(ptr, size - align));
                    }
                    self.allocate_block(size);
                    size -= align;
                    continue;
                }
                self.rest -= size;
                self.buf_ptr += size;
                return Some(self.allocation(ptr, size));
            }
            self.allocate_block(size.checked_add(alignment)?.checked_sub(1)?);
            if self.rest < size {
                // Only with an alignment of 0, where the original recurses
                // without end.
                return None;
            }
        }
    }

    /// The bytes of an allocation; empty when it is not one of this allocator.
    pub fn bytes(&self, a: &PodAllocation) -> &[u8] {
        self.blocks
            .get(a.block as usize)
            .and_then(|b| b.get(a.offset as usize..a.offset as usize + a.size as usize))
            .unwrap_or(&[])
    }

    /// The bytes of an allocation; empty when it is not one of this allocator.
    pub fn bytes_mut(&mut self, a: &PodAllocation) -> &mut [u8] {
        self.blocks
            .get_mut(a.block as usize)
            .and_then(|b| b.get_mut(a.offset as usize..a.offset as usize + a.size as usize))
            .unwrap_or(&mut [])
    }

    fn allocation(&self, offset: u32, size: u32) -> PodAllocation {
        PodAllocation {
            block: (self.blocks.len() as u32).wrapping_sub(1),
            offset,
            size,
        }
    }

    /// `pod_allocator::allocate_block`
    fn allocate_block(&mut self, size: u32) {
        let size = size.max(self.block_size);
        if self.blocks.len() == self.blocks.capacity() {
            self.blocks
                .reserve_exact(self.block_ptr_inc.max(1) as usize);
        }
        self.blocks.push(vec![0; size as usize]);
        self.buf_ptr = 0;
        self.rest = size;
    }
}

/// `quick_sort_threshold`
pub const QUICK_SORT_THRESHOLD: u32 = 9;

/// `swap_elements`
#[inline]
pub fn swap_elements<T>(a: &mut T, b: &mut T) {
    core::mem::swap(a, b);
}
