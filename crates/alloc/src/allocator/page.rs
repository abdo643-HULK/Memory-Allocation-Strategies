// https://www.codeproject.com/articles/Allocating-Memory-on-Linux-and-Windows
// https://www.cs.uaf.edu/2016/fall/cs301/lecture/11_02_mmap.html
// https://membarrier.wordpress.com/2024/08/10/memory-management-the-mmap-call/

#![allow(unused)]

saga_core::cfg_if! {
	if #[cfg(unix)] {
		mod unix;
		use unix as pal;
	} else if #[cfg(windows)] {
		mod windows;
		use windows as pal;
	} else {
		compile_error!("Unsupported platform");
	}
}

use saga_core::{
	alloc::{GlobalAlloc, Layout},
	mem::ManuallyDrop,
	num::NonZero,
};

use saga_core::{
	alloc::MemoryPool,
	mem::{self, Alignment, Bytes},
	ptr::{self, NonNull, PtrExt, non_null::NonNullExt},
	target::{CPU, Cpu, CpuArch, OS, os::Name},
};
use saga_pal::linux::auxv::AuxEntry;
use saga_sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use crate::{
	allocator::{AllocError, Allocator, util},
	log,
	util::try_err,
};

static NEXT_MMAP_ADDR_HINT: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());

pub fn page_size() -> u32 {
	match mem::MIN_PAGE_SIZE == mem::MAX_PAGE_SIZE {
		true if mem::MIN_PAGE_SIZE.is_some() => const { mem::MIN_PAGE_SIZE.unwrap() as u32 },
		_ => query_page_size(),
	}
}

pub fn query_page_size() -> u32 {
	static CACHED_VALUE: AtomicU32 = AtomicU32::new(0);

	match NonZero::new(CACHED_VALUE.load(Ordering::Relaxed)) {
		Some(page_size) => page_size.get(),
		_ => {
			let size = raw_query_page_size();
			CACHED_VALUE.store(size, Ordering::Relaxed);
			size
		},
	}
}

pub fn raw_query_page_size() -> u32 {
	match const { OS.name } {
		// if (builtin.link_libc) @intCast(std.c.sysconf(@intFromEnum(std.c._SC.PAGESIZE))) else std.os.linux.getauxval(std.elf.AT_PAGESZ);
		Name::Linux => saga_pal::linux::auxv::PageSize::get().unwrap(),
		Name::Windows => saga_pal::windows::sysinfo::SystemInfo::get().page_size,
		Name::MacOS | Name::IOS | Name::TvOS | Name::VisionOS | Name::WatchOS => {
			//         const task_port = std.c.mach_task_self();
			//         // mach_task_self may fail "if there are any resource failures or other errors".
			//         if (task_port == std.c.TASK.NULL)
			//             break :blk 0;
			//         var info_count = std.c.TASK.VM.INFO_COUNT;
			//         var vm_info: std.c.task_vm_info_data_t = undefined;
			//         vm_info.page_size = 0;
			//         _ = std.c.task_info(
			//             task_port,
			//             std.c.TASK.VM.INFO,
			//             @as(std.c.task_info_t, @ptrCast(&vm_info)),
			//             &info_count,
			//         );
			//         assert(vm_info.page_size != 0);
			//         break :blk @intCast(vm_info.page_size);
			todo!()
		},
		_ if OS.family == saga_core::target::OsFamily::Unix => {
			saga_pal::unix::sys::sysconf(saga_pal::unix::sys::_SC_PAGESIZE) as u32
		},
		Name::Freestanding | Name::Unknown => {
			// compile_error!("Unsupported target: freestanding/other");
			panic!("Unsupported target: freestanding/other");
		},
		_ => {
			// @compileError("pageSize on " ++ @tagName(builtin.cpu.arch) ++ "-" ++ @tagName(builtin.os.tag) ++ " is not supported without linking libc, using the default implementation"),
			4096 // Fallback to 4KiB for unknown OSes
		},
	}

	// assert(size >= page_size_min);
	// assert(size <= page_size_max);
}

// https://github.com/v8/v8/blob/main/src/base/page-allocator.cc

// WIN32: https://github.com/WebKit/WebKit/blob/0947bca58fdb441e0b10287815920c570b65bb61/Source/WTF/wtf/win/OSAllocatorWin.cpp
// POSIX: https://github.com/WebKit/WebKit/blob/0947bca58fdb441e0b10287815920c570b65bb61/Source/WTF/wtf/posix/OSAllocatorPOSIX.cpp
// PS: https://github.com/WebKit/WebKit/blob/0947bca58fdb441e0b10287815920c570b65bb61/Source/WTF/wtf/playstation/OSAllocatorPlayStation.cpp

#[derive(Debug)]
pub struct PlatformPageAllocator {
	imp: pal::PageAllocator,
}

static_assertions::assert_impl_all!(PlatformPageAllocator: Allocator, Send);

impl PlatformPageAllocator {
	pub fn new() -> Self {
		Self {
			imp: pal::PageAllocator::new(),
		}
	}
}

impl PlatformPageAllocator {
	pub unsafe fn request_pages(&self, layout: Layout, memory_pool: MemoryPool) -> Result<Allocation, AllocError> {
		Ok(Allocation::from_raw(unsafe {
			self.imp.request_pages(layout, memory_pool)?
		}))
	}

	pub unsafe fn release_pages(&self, allcoation: Allocation) {
		unsafe { self.imp.release_pages(allcoation.into_raw()) }
	}

	pub unsafe fn request_virtual_pages(&self, request: VirtualRequest) -> Result<Allocation, AllocError> {
		Ok(Allocation::from_raw(unsafe {
			self.imp.request_virtual_pages(request)?
		}))
	}
}

unsafe impl Allocator for PlatformPageAllocator {
	/// This function is used for both `allocate` and `allocate_zeroed` because windows `VirtualAlloc` and `mmap(..., MAP_ANONYMOUS)`
	/// guarantees zeroed memory.
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		if (layout.size() >= (usize::MAX - self.imp.page_size() as usize)) {
			return Err(AllocError);
		}

		self.imp.allocate(layout)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.imp.allocate(layout) }

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.imp.resize::<false>(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.imp.resize::<true>(ptr, layout, new_size) }
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.imp.deallocate(ptr, layout) } }
}

impl Default for PlatformPageAllocator {
	fn default() -> Self { Self::new() }
}

pub trait RawAllocation {
	fn info(&self) -> AllocationInfo;
}

#[derive(Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Allocation(NonNull<dyn RawAllocation>);
static_assertions::assert_impl_all!(Allocation: Send, Sync);

// SAFETY: The underlying RawAllocation is Send + Sync and Allocation only provides shared access to it.
unsafe impl Send for Allocation {}
unsafe impl Sync for Allocation {}

impl Allocation {
	pub fn new<A: RawAllocation + 'static>(raw: NonNull<A>) -> Self { Self(raw) }

	pub fn raw(&self) -> &dyn RawAllocation { unsafe { self.0.as_ref() } }

	pub fn info(&self) -> AllocationInfo { self.raw().info() }

	pub fn into_raw(self) -> NonNull<dyn RawAllocation> { ManuallyDrop::new(self).0 }

	pub const fn from_raw(raw: NonNull<dyn RawAllocation>) -> Self { Self(raw) }
}

impl Drop for Allocation {
	fn drop(&mut self) {
		//! The actual deallocation is handled by the allocator that created this AllocationInfo.
		debug_assert!(false, "AllocationInfo should not be dropped directly.");
	}
}

// Stores page allocation information such as MemoryLocation, size, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AllocationInfo {
	pub pool: saga_core::alloc::MemoryPool,
	pub ptr: NonNull<u8>,
	pub size: usize,
}

bitflags::bitflags! {
	/// Memory allocation types
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct VirtualAllocType: u8 {
		const COMMIT = 1 << 0;
		const RESERVE = 1 << 1;
	}
}

pub enum VirtualRequest<'a> {
	Reserve {
		base_addr: Option<NonZero<usize>>,
		size: usize,
	},
	Commit {
		allocation: &'a Allocation,
		offset: usize, // NOTE: This should actually be a range but because `Range` is not `Copy`, we use offset + size for simplicity.
		size: usize,
	},
	Decommit {
		allocation: &'a Allocation,
		offset: usize,
		size: usize,
	},
	Release {
		allocation: Allocation,
	},
}

#[derive(Debug)]
pub struct VirtalPageAllocator;

impl VirtalPageAllocator {
	pub const fn new() -> Self { Self }

	pub fn request() {}

	pub fn commit() {}
}

impl Default for VirtalPageAllocator {
	fn default() -> Self { Self::new() }
}

const PAGE_ALIGNMENT: Alignment = const { Alignment::new(mem::MIN_PAGE_SIZE.unwrap()).unwrap() };

#[inline(always)]
const fn align_size(layout: Layout) -> Option<usize> { mem::round_up_to(layout.size(), const { PAGE_ALIGNMENT }) }

#[inline(always)]
fn align_ptr(ptr: *mut u8) -> *mut u8 { unsafe { PtrExt::align_up(ptr, PAGE_ALIGNMENT).unwrap_unchecked() } }

#[inline(always)]
fn align_non_null(ptr: NonNull<u8>) -> NonNull<u8> {
	unsafe { NonNullExt::align_up(ptr, PAGE_ALIGNMENT).unwrap_unchecked() }
}

#[cfg(test)]
mod tests {
	use saga_core::{cell::UnsafeCell, mem::MaybeUninit, ops::Deref};
	use std::sync::{LazyLock, Once, OnceLock};

	use crate::boxed::Box;

	use super::*;

	// static PAGE_ALLOCATOR: Wrapper = Wrapper::new();
	static PAGE_ALLOCATOR: OnceLock<PlatformPageAllocator> = OnceLock::new();

	struct Wrapper {
		once: Once,
		page_allocator: UnsafeCell<MaybeUninit<PlatformPageAllocator>>,
	}

	impl Wrapper {
		pub const fn new() -> Self {
			Self {
				once: Once::new(),
				page_allocator: UnsafeCell::new(MaybeUninit::uninit()),
			}
		}

		pub fn get() -> &'static PlatformPageAllocator { PAGE_ALLOCATOR.get_or_init(|| PlatformPageAllocator::new()) }
	}

	impl Drop for Wrapper {
		fn drop(&mut self) {
			if self.once.is_completed() {
				unsafe { self.page_allocator.get_mut().assume_init_drop() }
			}
		}
	}

	impl Deref for Wrapper {
		type Target = PlatformPageAllocator;

		fn deref(&self) -> &Self::Target {
			self.once.call_once_force(|_state| {
				unsafe {
					self.page_allocator
						.get()
						.write((|| MaybeUninit::new(PlatformPageAllocator::new()))())
				};
			});

			// SAFETY:
			// There are four possible scenarios:
			// * the closure was called and initialized `value`.
			// * the closure was called and panicked, so this point is never reached.
			// * the closure was not called, but a previous call initialized `value`.
			// * the closure was not called because the Once is poisoned, which we handled above.
			// So `value` has definitely been initialized and will not be modified again.
			unsafe { (*self.page_allocator.get()).assume_init_ref() }
		}
	}

	unsafe impl Sync for Wrapper {}
	unsafe impl Send for Wrapper {}

	#[test]
	fn test_page_allocator() {
		// let allocator = Wrapper::get();
		let allocator = ::alloc::boxed::Box::new(PlatformPageAllocator::new());
		let layout = Layout::from_size_align(4096, 4096).unwrap();
		let slice = allocator.allocate(layout).unwrap();
		unsafe { allocator.deallocate(slice.cast::<u8>(), layout) };
	}

	#[test]
	fn test_page_allocator_alloc_zeroed() {
		let x: u32 = u32::MAX;
		let y = x as i32;

		assert_eq!(y, -1);
	}
}
