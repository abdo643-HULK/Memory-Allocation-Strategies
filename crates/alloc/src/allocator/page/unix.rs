#![allow(unused)]

use saga_core::{
	alloc::{GlobalAlloc, Layout},
	ptr::{self, NonNull},
};

use saga_core::{
	mem::{self, Alignment},
	target::{OS, os::Name},
};
use saga_pal::{linux, unix as pal};
use saga_sync::atomic::{AtomicPtr, Ordering};

use crate::{
	allocator::{AllocError, Allocator, util},
	log,
	util::try_err,
};

use saga_core::target::Name;

const DEFAULT_PAGE_ALIGNMENT: Alignment = unsafe { Alignment::new_unchecked(mem::DEFAULT_PAGE_SIZE) };

// https://github.com/v8/v8/blob/main/src/base/page-allocator.cc
// https://stackoverflow.com/questions/21175790/virtualqueryex-alternative-for-linux-how-to-get-virtual-memory-range-of-anothe

// POSIX: https://github.com/WebKit/WebKit/blob/0947bca58fdab441e0b10287815920c570b65bb61/Source/WTF/wtf/posix/OSAllocatorPOSIX.cpp
// PS: https://github.com/WebKit/WebKit/blob/0947bca58fdb441e0b10287815920c570b65bb61/Source/WTF/wtf/playstation/OSAllocatorPlayStation.cpp
#[derive(Debug)]
pub struct PageAllocator;

static_assertions::assert_impl_all!(PageAllocator: Allocator,  Send, Sync);

impl PageAllocator {
	pub const fn new() -> Self { Self }
}

impl PageAllocator {
	/// This function is used for both `allocate` and `allocate_zeroed` because windows `VirtualAlloc` and `mmap(..., MAP_ANONYMOUS)` guarantees zeroed memory.
	fn alloc_impl(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// same as: aligned_len = offset & !(sysconf(_SC_PAGE_SIZE) - 1);
		let aligned_len = try_err!(super::align_size(layout));

		const INVALID_FILE_DESCRIPTOR: i32 = -1;
		const OFFSET: u64 = 0;

		let hint = NEXT_MMAP_ADDR_HINT.load(Ordering::Relaxed);
		let slice = unsafe {
			pal::mmap(
				NonNull::new(hint),
				aligned_len,
				(pal::sys::PROT_READ | pal::sys::PROT_WRITE) as u32,
				(pal::sys::MAP_PRIVATE | pal::sys::MAP_ANONYMOUS) as u32,
				INVALID_FILE_DESCRIPTOR,
				OFFSET,
			)
		}
		.or(Err(AllocError))?;

		debug_assert!(mem::is_aligned_to(
			slice.as_ptr().cast::<u8>() as usize,
			DEFAULT_PAGE_ALIGNMENT
		));

		let next_hint = unsafe { mem::align_forward(slice.cast::<u8>().add(aligned_len), DEFAULT_PAGE_ALIGNMENT) };

		let _ = NEXT_MMAP_ADDR_HINT.compare_exchange(hint, next_hint.as_ptr(), Ordering::Relaxed, Ordering::Relaxed);

		Ok(slice)
	}

	fn resize_in_place<const GROW: bool>(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<(), AllocError> {
		let new_size_aligned = try_err!(super::align_size(new_layout));
		let old_size_aligned = try_err!(super::align_size(old_layout));

		if new_size_aligned == old_size_aligned {
			return Ok(());
		}

		if new_size_aligned > old_size_aligned {
			return Err(AllocError);
		}

		// TODO: Use mremap:
		// - https://man7.org/linux/man-pages/man2/mremap.2.html
		// - https://man.freebsd.org/cgi/man.cgi?query=mremap&manpath=NetBSD+5.0
		// - https://man.netbsd.org/mremap.2
		match OS.name {
			// TODO: Use mremap because it is more efficient and also allows resizing in-place. Net/FreeBSD don't state if they support in-place resizing.
			Name::Linux => unsafe {
				linux::mremap(
					NonNull::slice_from_raw_parts(ptr, old_size_aligned),
					// NOTE: The docs don't state if the new size must be aligned to the page size
					new_size_aligned,
					linux::MemoryRemapFlags::empty(),
				);
			},
			_ => {
				let new_ptr_end = unsafe { ptr.add(new_size_aligned) };
				// TODO: if the next_mmap_addr_hint is within the unmapped range, update it
				unsafe {
					pal::munmap(NonNull::slice_from_raw_parts(
						new_ptr_end,
						old_size_aligned - new_size_aligned,
					));
				}
			},
		}

		Ok(())
	}

	unsafe fn dealloc(&self, ptr: NonNull<u8>, layout: Layout) {
		let res = unsafe { pal::munmap(NonNull::slice_from_raw_parts(ptr, super::align_size(layout).unwrap())) };
		#[cfg(debug_assertions)]
		let _ = res.map_err(|e| log::warn!("Failed to free memory {:p} with layout: {:?} - {}", ptr, layout, e));
	}
}

unsafe impl Allocator for PageAllocator {
	fn name(&self) -> &str { "UnixPageAllocator" }

	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout) }

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		util::grow_from_in_place(self, ptr, old_layout, new_layout)
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		util::grow_zeroed_from_in_place(self, ptr, old_layout, new_layout)
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		util::shrink_from_in_place(self, ptr, old_layout, new_layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.dealloc(ptr, layout) }
}

impl Default for PageAllocator {
	fn default() -> Self { Self::new() }
}
