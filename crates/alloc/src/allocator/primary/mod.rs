use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use saga_core::{alloc::AllocError, mem::Alignment};
use saga_sync::atomic::{Atomic, Ordering};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct System;

pub struct PageOptions {
	page_bits: Option<u8>,
	page_size: Option<usize>,
	start_addr: Option<NonZero<usize>>,
}

impl PageOptions {
	pub const fn new() -> Self {
		Self {
			page_bits: None,
			page_size: None,
			start_addr: None,
		}
	}

	pub const fn page_size(&mut self, size: usize) -> &mut Self {
		self.page_size = Some(size);
		self
	}

	pub const fn huge(&mut self, page_bits: Option<u8>) -> &mut Self { self }

	pub const fn start_addr(&mut self, addr: NonZero<usize>) -> &mut Self { self }
}

pub struct SystemPageAllocator {
	addr: Atomic<usize>,
	page_size: usize,
}

impl SystemPageAllocator {
	pub fn addr(&self) -> Option<NonZero<usize>> { NonZero::new(self.addr.load(Ordering::Relaxed)) }

	pub fn map(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let Some(size) = NonZero::new(layout.size()) else {
			return Ok(NonNull::from_ref(&[]));
		};

		if size.get() >= isize::MAX as usize - self.page_size {
			return Err(AllocError);
		}

		let page_alignment = unsafe { Alignment::new_unchecked(self.page_size) };

		let aligned_size = unsafe { saga_core::mem::round_up_to(size.get(), page_alignment).unwrap_unchecked() };
		let max_drop_size = layout.align() - layout.align().min(self.page_size);
		let overalloc_size = match max_drop_size <= aligned_size - size.get() {
			true => aligned_size,
			false => unsafe {
				saga_core::mem::round_up_to(aligned_size + max_drop_size, page_alignment).unwrap_unchecked()
			},
		};

		let next_addr = self.addr();
		let next_addr =
			next_addr.map(|addr| unsafe { NonNull::new_unchecked(core::ptr::without_provenance_mut(addr.get())) });

		let ptr = match saga_core::target::OS.family {
			saga_core::target::OsFamily::Unix | saga_core::target::OsFamily::Wasm => unsafe {
				saga_pal::unix::mmap(
					next_addr,
					overalloc_size,
					(saga_pal::unix::sys::PROT_READ | saga_pal::unix::sys::PROT_WRITE) as u32,
					(saga_pal::unix::sys::MAP_PRIVATE | saga_pal::unix::sys::MAP_ANONYMOUS) as u32,
					-1,
					0,
				)
				.map_err(|_| AllocError)
			},
			saga_core::target::OsFamily::Windows => unsafe {
				saga_pal::windows::virtual_alloc(
					next_addr,
					layout.size(),
					saga_pal::windows::AllocationType::RESERVE | saga_pal::windows::AllocationType::COMMIT,
					saga_pal::windows::PageProtection::READWRITE,
					&[],
				)
				.map_err(|_| AllocError)
			},
		}?;

		let next_addr = next_addr.map_or(0, |ptr| ptr.addr().get());

		_ = self.addr.compare_exchange(
			next_addr,
			next_addr + aligned_size,
			Ordering::Relaxed,
			Ordering::Relaxed,
		);

		Ok(ptr)
	}

	pub fn unmap(&self, ptr: NonNull<u8>, layout: Layout) {}
}
