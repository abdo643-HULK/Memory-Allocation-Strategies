/// https://learn.microsoft.com/en-us/windows/win32/memory/memory-management-functions
///
use saga_core::{
	alloc::{GlobalAlloc, Layout},
	num::NonZero,
	ptr::{self, NonNull},
};

use saga_core::{
	alloc::MemoryPool,
	log::warn,
	mem::{self, Alignment, Bytes, MIN_PAGE_SIZE},
	target::{CPU, Cpu, CpuArch, OS, os::Name},
};
use saga_pal::windows::{self as pal, FreeType, PageProtection, sysinfo::SystemInfo};
use saga_sync::{
	SpinMutex,
	atomic::{AtomicPtr, Ordering},
};

use crate::{
	SizedTypeProperties,
	allocator::{
		AllocError,
		Allocator,
		FixedAllocator,
		ResizeOp,
		fixed::{LocalFixedAllocator, LocalFixedBufferAllocator},
		page::{AllocationInfo, RawAllocation, VirtualAllocType, VirtualRequest},
		util,
	},
	log,
	util::try_err,
};

// https://github.com/v8/v8/blob/main/src/base/page-allocator.cc

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AllocationType {
	Base,
	SubRegion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Allocation {
	info: AllocationInfo,
	ty: AllocationType,
}

unsafe impl Send for AllocationInfo {}
unsafe impl Sync for AllocationInfo {}

impl super::RawAllocation for Allocation {
	fn info(&self) -> AllocationInfo {
		// TODO: Look into VirtualQuery
		self.info
	}
}

const MIN_PAGE_COUNT: usize = Bytes::GiB(16).as_bytes() / MIN_PAGE_SIZE.unwrap();
const SYSTEM_ALLOCATION_CAPACITY: usize = MIN_PAGE_COUNT / size_of::<Allocation>();

static ALLOCATOR_INFO: SpinMutex<FixedAllocator<Allocation, SYSTEM_ALLOCATION_CAPACITY>> =
	SpinMutex::new(unsafe { LocalFixedAllocator::new() });

// WIN32: https://github.com/WebKit/WebKit/blob/0947bca58fdb441e0b10287815920c570b65bb61/Source/WTF/wtf/win/OSAllocatorWin.cpp
#[derive(Debug)]
pub struct PageAllocator {
	// info_allocator: SpinMutex<FixedAllocator<Allocation, SYSTEM_ALLOCATION_CAPACITY>>,
	page_size: u32,
}

static_assertions::assert_impl_all!(PageAllocator: Allocator, Send);

unsafe impl Send for PageAllocator {}

impl PageAllocator {
	pub fn new() -> Self {
		pub use pal::sys::sysinfo::{GetSystemInfo, SYSTEM_INFO};

		Self {
			// info_allocator: SpinMutex::new(FixedAllocator::default()),
			page_size: SystemInfo::get().page_size,
		}
	}
}

impl PageAllocator {
	pub fn page_size(&self) -> u32 { self.page_size }

	pub unsafe fn request_pages(
		&self,
		layout: Layout,
		memory_pool: MemoryPool,
	) -> Result<NonNull<dyn RawAllocation>, AllocError> {
		match memory_pool {
			MemoryPool::CpuAccessible => unsafe {
				self.request_virtual_pages(VirtualRequest::Reserve {
					base_addr: None,
					size: try_err!(super::align_size(layout)),
				})
			},
			_ => {
				warn!("Only MemoryPool::CpuAccessible is supported");
				Err(AllocError)
			},
		}
	}

	pub unsafe fn release_pages(&self, raw: NonNull<dyn RawAllocation>) {
		let allocation = unsafe { raw.cast::<Allocation>().as_ref() };
		let info = unsafe { allocation.info() };

		if allocation.ty != AllocationType::Base {
			return;
		}

		#[allow(unused_variables)]
		let res = unsafe { pal::virtual_free(NonNull::slice_from_raw_parts(info.ptr, 0), FreeType::RELEASE) };
		debug_assert!(res.is_ok(), "VirtualFree failed");

		// unsafe { self.info_allocator.lock().deallocate(raw.cast(), Allocation::LAYOUT) };
		ALLOCATOR_INFO.lock().deallocate(raw.cast(), Allocation::LAYOUT);
	}

	pub unsafe fn request_virtual_pages(
		&self,
		request: VirtualRequest,
	) -> Result<NonNull<dyn RawAllocation>, AllocError> {
		// This function only makes sense for CPU-accessible memory.
		match request {
			VirtualRequest::Reserve { size, base_addr } => unsafe {
				let address = base_addr.map(|addr| NonNull::new_unchecked(ptr::without_provenance_mut(addr.get())));

				match pal::virtual_alloc(
					address,
					size,
					pal::AllocationType::RESERVE,
					PageProtection::NOACCESS,
					&[pal::ExtendedParam::new(pal::ExtendedParamDesc::AddressRequirements(
						&pal::sys::memory::MEM_ADDRESS_REQUIREMENTS {
							LowestStartingAddress: address.map_or(ptr::null_mut(), |addr| addr.as_ptr().cast()),
							HighestEndingAddress: ptr::null_mut(),
							Alignment: self.page_size as usize,
						},
					))],
				) {
					Ok(ptr) => {
						let allocation = ALLOCATOR_INFO
							.lock()
							.allocate(Allocation::LAYOUT)
							.map_err(|_| AllocError)?
							.cast::<Allocation>();

						unsafe {
							allocation.write(Allocation {
								info: AllocationInfo {
									pool: MemoryPool::CpuAccessible,
									ptr: ptr.cast(),
									size,
								},
								ty: AllocationType::Base,
							});
						}

						Ok(allocation)
					},
					Err(_) => Err(AllocError),
				}
			},
			VirtualRequest::Commit {
				allocation,
				offset,
				size,
			} => {
				let raw = allocation.raw();
				let info = raw.info();

				match unsafe {
					pal::virtual_alloc(
						Some(info.ptr.add(offset)),
						size,
						pal::AllocationType::COMMIT,
						PageProtection::READWRITE,
						&[],
					)
				} {
					Ok(ptr) => todo!(),
					Err(_) => todo!(),
				}
			},
			VirtualRequest::Decommit {
				allocation,
				offset,
				size,
			} => {
				let raw = allocation.raw();
				let info = raw.info();

				unsafe { pal::virtual_free(NonNull::slice_from_raw_parts(info.ptr, info.size), FreeType::DECOMMIT) }
					.map_err(|_| AllocError)?;

				Ok(todo!())
			},
			VirtualRequest::Release { allocation } => {
				let raw = allocation.raw();
				let info = raw.info();

				#[allow(unused_variables)]
				let res = unsafe { pal::virtual_free(NonNull::slice_from_raw_parts(info.ptr, 0), FreeType::RELEASE) };
				debug_assert!(res.is_ok(), "VirtualFree failed");

				unsafe {
					ALLOCATOR_INFO
						.lock()
						.deallocate(allocation.into_raw().cast(), Allocation::LAYOUT)
				};

				Ok(todo!())
			},
		}
	}

	pub fn commit(
		&self,
		allocation: NonNull<dyn RawAllocation>,
		offset: usize,
		size: usize,
	) -> Result<NonNull<dyn RawAllocation>, AllocError> {
		let raw = unsafe { allocation.cast::<Allocation>().as_ref() };
		let info = unsafe { raw.info() };

		if offset + size > info.size {
			return Err(AllocError);
		}

		match unsafe {
			pal::virtual_alloc(
				Some(unsafe { info.ptr.add(offset) }),
				size,
				pal::AllocationType::COMMIT,
				PageProtection::READWRITE,
				&[],
			)
		} {
			Ok(_ptr) => Ok(allocation),
			Err(_) => Err(AllocError),
		}
	}

	pub fn decommit(
		&self,
		allocation: NonNull<dyn RawAllocation>,
		offset: usize,
		size: usize,
	) -> Result<(), AllocError> {
		let raw = unsafe { allocation.cast::<Allocation>().as_ref() };
		let info = unsafe { raw.info() };

		if offset + size > info.size {
			return Err(AllocError);
		}

		unsafe {
			pal::virtual_free(
				NonNull::slice_from_raw_parts(info.ptr.add(offset), size),
				FreeType::DECOMMIT,
			)
		}
		.map_err(|_| AllocError)?;

		Ok(())
	}
}

impl PageAllocator {
	pub unsafe fn resize<const GROW_ZEROED: bool>(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		// new_layout: Layout,
	) -> Result<(), AllocError> {
		let old_size_aligned = try_err!(super::align_size(layout));
		let new_size_aligned = try_err!(mem::round_up_to(
			new_size.get(),
			const { Alignment::new(mem::MIN_PAGE_SIZE.unwrap()).unwrap() }
		));

		match ResizeOp::new(old_size_aligned, new_size_aligned) {
			None | Some(ResizeOp::Shrink) => Ok(()),
			Some(ResizeOp::Grow) => {
				let (old_ptr_end, new_ptr_end) = unsafe {
					(
						ptr.as_ptr().add(layout.size()),
						super::align_ptr(ptr.as_ptr().add(new_size_aligned)),
					)
				};

				if old_ptr_end > new_ptr_end {
					// For shrinking that is not releasing, we will only
					// decommit the pages not needed anymore.
					unsafe {
						pal::virtual_free(
							NonNull::slice_from_raw_parts(
								NonNull::new_unchecked(new_ptr_end),
								old_size_aligned - new_size_aligned,
							),
							FreeType::DECOMMIT,
						)
					};
				}

				Ok(())
			},
		}
	}

	pub unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let _res = unsafe {
			// If the free_type parameter is MEM_RELEASE, ptr must be have a length of 0.
			pal::virtual_free(NonNull::slice_from_raw_parts(ptr, 0), pal::FreeType::RELEASE)
		};

		#[cfg(debug_assertions)]
		let _ = _res.map_err(|e| log::warn!("Failed to free memory {:p} with layout: {:?} - {}", ptr, layout, e));
	}

	fn round_to_page_size(&self, size: usize) -> usize {
		let page_size = self.page_size as usize;
		(size + page_size - 1) & !(page_size - 1)
	}
}

unsafe impl Allocator for PageAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// same as: aligned_len = offset & !(sysconf(_SC_PAGE_SIZE) - 1);
		let aligned_len = try_err!(super::align_size(layout));

		unsafe {
			pal::virtual_alloc(
				None,
				aligned_len,
				pal::AllocationType::COMMIT | pal::AllocationType::RESERVE,
				PageProtection::READWRITE,
				&[],
			)
		}
		.or(Err(AllocError))
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }
}

pub fn map(layout: Layout) -> Option<NonNull<[u8]>> {
	// var base_addr: ?*anyopaque = null;
	// var size: windows.SIZE_T = n;

	// var status = ntdll.NtAllocateVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), 0, &size, windows.MEM_COMMIT | windows.MEM_RESERVE, windows.PAGE_READWRITE);

	// if (status == SUCCESS and mem.isAligned(@intFromPtr(base_addr), alignment_bytes)) {
	//     return @ptrCast(base_addr);
	// }

	// if (status == SUCCESS) {
	//     var region_size: windows.SIZE_T = 0;
	//     _ = ntdll.NtFreeVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), &region_size, windows.MEM_RELEASE);
	// }

	// const overalloc_len = n + alignment_bytes - page_size;
	// const aligned_len = mem.alignForward(usize, n, page_size);

	// base_addr = null;
	// size = overalloc_len;

	// status = ntdll.NtAllocateVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), 0, &size, windows.MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, windows.PAGE_NOACCESS);

	// if (status != SUCCESS) return null;

	// const placeholder_addr = @intFromPtr(base_addr);
	// const aligned_addr = mem.alignForward(usize, placeholder_addr, alignment_bytes);
	// const prefix_size = aligned_addr - placeholder_addr;

	// if (prefix_size > 0) {
	//     var prefix_base = base_addr;
	//     var prefix_size_param: windows.SIZE_T = prefix_size;
	//     _ = ntdll.NtFreeVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&prefix_base), &prefix_size_param, windows.MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
	// }

	// const suffix_start = aligned_addr + aligned_len;
	// const suffix_size = (placeholder_addr + overalloc_len) - suffix_start;
	// if (suffix_size > 0) {
	//     var suffix_base = @as(?*anyopaque, @ptrFromInt(suffix_start));
	//     var suffix_size_param: windows.SIZE_T = suffix_size;
	//     _ = ntdll.NtFreeVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&suffix_base), &suffix_size_param, windows.MEM_RELEASE | MEM_PRESERVE_PLACEHOLDER);
	// }

	// base_addr = @ptrFromInt(aligned_addr);
	// size = aligned_len;

	// status = ntdll.NtAllocateVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), 0, &size, windows.MEM_COMMIT | MEM_PRESERVE_PLACEHOLDER, windows.PAGE_READWRITE);

	// if (status == SUCCESS) {
	//     return @ptrCast(base_addr);
	// }

	// base_addr = @as(?*anyopaque, @ptrFromInt(aligned_addr));
	// size = aligned_len;
	// _ = ntdll.NtFreeVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), &size, windows.MEM_RELEASE);

	None
}

pub fn unmap(memory: NonNull<[u8]>) {
	// var base_addr: ?*anyopaque = memory.ptr;
	// var region_size: windows.SIZE_T = 0;
	// _ = ntdll.NtFreeVirtualMemory(windows.GetCurrentProcess(), @ptrCast(&base_addr), &region_size, windows.MEM_RELEASE);
}
