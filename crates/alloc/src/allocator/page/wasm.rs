#![cfg(target_family = "wasm")]

use saga_core::{
	alloc::Layout,
	cell::{RefCell, UnsafeCell},
	num::NonZero,
	ptr::NonNull,
};

use saga_core::target::{CPU, OS};
use saga_core::alloc::AllocError;

static_assertions::const_assert_eq!(super::MIN_PAGE_SIZE.unwrap().get(), super::MAX_PAGE_SIZE.unwrap().get());

pub const PAGE_SIZE: u32 = super::MIN_PAGE_SIZE.unwrap().get();
pub const BIGPAGE_SIZE: usize = super::MAX_PAGE_SIZE.unwrap().get() as usize;

const PAGES_PER_BIGPAGE: usize = BIGPAGE_SIZE / PAGE_SIZE as usize;
const BIGPAGE_COUNT: usize = usize::MAX / BIGPAGE_SIZE;

const fn log2(x: usize) -> usize { (usize::BITS - 1) as usize - x.leading_zeros() as usize }

/// Because of storing free list pointers, the minimum size class is 3.
const MIN_CLASS: usize = log2((size_of::<usize>() + 1).next_power_of_two());
const SIZE_CLASS_COUNT: usize = log2(BIGPAGE_SIZE) - MIN_CLASS;
/// 0 - 1 bigpage
/// 1 - 2 bigpages
/// 2 - 4 bigpages
/// etc.
const BIG_SIZE_CLASS_COUNT: usize = log2(BIGPAGE_COUNT);

#[derive(Debug)]
pub struct Allocator {
	next_addrs: UnsafeCell<[usize; SIZE_CLASS_COUNT]>,
	/// For each size class, points to the freed pointer.
	frees: UnsafeCell<[usize; SIZE_CLASS_COUNT]>,
	/// For each big size class, points to the freed pointer.
	big_frees: UnsafeCell<[Option<NonNull<u8>>; BIG_SIZE_CLASS_COUNT]>,
}

impl Allocator {
	pub const fn new() -> Self {
		Self {
			next_addrs: UnsafeCell::new([0; SIZE_CLASS_COUNT]),
			frees: UnsafeCell::new([0; SIZE_CLASS_COUNT]),
			big_frees: UnsafeCell::new([None; BIG_SIZE_CLASS_COUNT]),
		}
	}
}

impl Allocator {
	pub fn next_addrs(&self) -> &[usize; SIZE_CLASS_COUNT] { unsafe { &*self.next_addrs.get() } }

	pub fn frees(&self) -> &[usize; SIZE_CLASS_COUNT] { unsafe { &*self.frees.get() } }

	pub fn big_frees(&self) -> &[Option<NonNull<u8>>; BIG_SIZE_CLASS_COUNT] { unsafe { &*self.big_frees.get() } }

	pub fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		//     // Make room for the freelist next pointer.
		//     const actual_len = @max(len +| @sizeOf(usize), alignment.toByteUnits());
		//     const slot_size = math.ceilPowerOfTwo(usize, actual_len) catch return null;
		//     const class = math.log2(slot_size) - min_class;
		//     if (class < size_class_count) {
		//         const addr = a: {
		//             const top_free_ptr = frees[class];
		//             if (top_free_ptr != 0) {
		//                 const node: *usize = @ptrFromInt(top_free_ptr + (slot_size - @sizeOf(usize)));
		//                 frees[class] = node.*;
		//                 break :a top_free_ptr;
		//             }

		//             const next_addr = next_addrs[class];
		//             if (next_addr % wasm.page_size == 0) {
		//                 const addr = allocBigPages(1);
		//                 if (addr == 0) return null;
		//                 //std.debug.print("allocated fresh slot_size={d} class={d} addr=0x{x}\n", .{
		//                 //    slot_size, class, addr,
		//                 //});
		//                 next_addrs[class] = addr + slot_size;
		//                 break :a addr;
		//             } else {
		//                 next_addrs[class] = next_addr + slot_size;
		//                 break :a next_addr;
		//             }
		//         };
		//         return @ptrFromInt(addr);
		//     }
		//     const bigpages_needed = bigPagesNeeded(actual_len);
		//     return @ptrFromInt(allocBigPages(bigpages_needed));

		todo!("Implement allocate")
	}

	pub fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		//     // We don't want to move anything from one size class to another, but we
		//     // can recover bytes in between powers of two.
		//     const buf_align = alignment.toByteUnits();
		//     const old_actual_len = @max(buf.len + @sizeOf(usize), buf_align);
		//     const new_actual_len = @max(new_len +| @sizeOf(usize), buf_align);
		//     const old_small_slot_size = math.ceilPowerOfTwoAssert(usize, old_actual_len);
		//     const old_small_class = math.log2(old_small_slot_size) - min_class;
		//     if (old_small_class < size_class_count) {
		//         const new_small_slot_size = math.ceilPowerOfTwo(usize, new_actual_len) catch return false;
		//         return old_small_slot_size == new_small_slot_size;
		//     } else {
		//         const old_bigpages_needed = bigPagesNeeded(old_actual_len);
		//         const old_big_slot_pages = math.ceilPowerOfTwoAssert(usize, old_bigpages_needed);
		//         const new_bigpages_needed = bigPagesNeeded(new_actual_len);
		//         const new_big_slot_pages = math.ceilPowerOfTwo(usize, new_bigpages_needed) catch return false;
		//         return old_big_slot_pages == new_big_slot_pages;
		//     }

		todo!("Implement resize")
	}

	pub fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		//     const buf_align = alignment.toByteUnits();
		//     const actual_len = @max(buf.len + @sizeOf(usize), buf_align);
		//     const slot_size = math.ceilPowerOfTwoAssert(usize, actual_len);
		//     const class = math.log2(slot_size) - min_class;
		//     const addr = @intFromPtr(buf.ptr);
		//     if (class < size_class_count) {
		//         const node: *usize = @ptrFromInt(addr + (slot_size - @sizeOf(usize)));
		//         node.* = frees[class];
		//         frees[class] = addr;
		//     } else {
		//         const bigpages_needed = bigPagesNeeded(actual_len);
		//         const pow2_pages = math.ceilPowerOfTwoAssert(usize, bigpages_needed);
		//         const big_slot_size_bytes = pow2_pages * bigpage_size;
		//         const node: *usize = @ptrFromInt(addr + (big_slot_size_bytes - @sizeOf(usize)));
		//         const big_class = math.log2(pow2_pages);
		//         node.* = big_frees[big_class];
		//         big_frees[big_class] = addr;
		//     }
	}

	fn alloc_big_pages(&self, pages: usize) -> NonNull<u8> {
		let pow2_pages = pages.next_power_of_two();
		let slot_size_bytes = pow2_pages * BIGPAGE_SIZE;
		let class = log2(pow2_pages);

		let top_free_ptr = self.big_frees()[class];
		if let Some(top_free_ptr) = top_free_ptr {
			let node = unsafe { top_free_ptr.byte_add(slot_size_bytes - core::mem::size_of::<usize>()) };

			let big_frees = unsafe { self.big_frees.get().as_mut().unwrap_unchecked() };
			big_frees[class] = Some(node);

			return top_free_ptr;
		}

		// let page_index = unsafe { core::arch::wasm32::memory_grow(0, pow2_pages * PAGES_PER_BIGPAGE) };
		// if page_index == -1 { return 0; }
		// return (page_index as usize) * PAGE_SIZE as usize

		todo!("Implement big page allocation")
	}
}

#[inline(always)]
fn big_pages_needed(byte_count: usize) -> usize {
	(byte_count + (BIGPAGE_SIZE + (core::mem::size_of::<usize>() - 1))) / BIGPAGE_SIZE
}
