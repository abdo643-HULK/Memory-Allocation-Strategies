use saga_core::{
	alloc::Layout,
	cell::Cell,
	fmt::Debug,
	marker::PhantomData,
	num::{NonZero, NonZeroUsize},
	panic::Location,
	ptr::NonNull,
};

use saga_core::{
	log::{debug, debug_log_debug, debug_warn, info, warn},
	mem::{self, Alignment},
	ptr::non_null::NonNullExt,
};
use saga_sync::atomic::{AtomicUsize, Ordering};

use self::__private as private;
use crate::{
	AllocError,
	Allocator,
	Owning,
	Resettable,
	SizedTypeProperties,
	allocator::{
		Global,
		GrowDirection,
		ResetHint,
		Unsupported,
		Usage,
		affix::AffixPolicy,
		calc_padding_with_header,
		combinator::{self, AffixAllocator},
		error,
		fixed_policies,
		marker::Markable,
		policies::{self, GrowBackward, GrowthDirection},
		strategy::fixed::{FixedBufferAllocator, Storage},
	},
	util::{self, initial_offset},
};

pub use self::double_ended::DoubleEndedStack;

const UNINIT_ID: usize = 0;
const EMPTY_SLICE: NonNull<[u8]> = NonNull::slice_from_raw_parts(NonNull::dangling(), 0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DebugInfo {
	id: usize,
	first_init_location: Option<&'static Location<'static>>,
	stats: DebugStats,
}

impl DebugInfo {
	#[track_caller]
	pub fn new() -> Self {
		Self {
			#[cfg(debug_assertions)]
			id: ID.fetch_add(1, Ordering::Relaxed),
			#[cfg(not(debug_assertions))]
			id: UNINIT_ID,
			first_init_location: Some(Location::caller()),
			stats: DebugStats::default(),
		}
	}

	pub const fn uninit() -> Self {
		Self {
			id: UNINIT_ID,
			first_init_location: None,
			stats: DebugStats {
				total_allocs: 0,
				total_deallocs: 0,
				total_bytes_allocated: 0,
				total_bytes_deallocated: 0,
				total_bytes_reallocated: 0,
				total_reallocs: 0,
			},
		}
	}

	#[track_caller]
	pub fn init(&mut self) {
		#[cfg(debug_assertions)]
		{
			self.id = ID.fetch_add(1, Ordering::Relaxed);
		}
		self.first_init_location = Some(Location::caller());
	}
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DebugStats {
	pub total_allocs: usize,
	pub total_deallocs: usize,
	pub total_bytes_allocated: usize,
	pub total_bytes_deallocated: usize,
	pub total_bytes_reallocated: usize,
	pub total_reallocs: usize,
}

#[cfg(debug_assertions)]
pub(super) static ID: AtomicUsize = AtomicUsize::new(1);

// region: Stack

#[derive(Debug, PartialEq)]
pub struct Stack<A: Allocator = Global, G: GrowthDirection = GrowBackward> {
	pub(super) affix: AffixAllocator<FixedBufferAllocator<A, fixed_policies::Local, G>, StackPolicy<A, G>>,
}

static_assertions::assert_impl_all!(Stack: Send);
static_assertions::assert_not_impl_all!(Stack:  Sync);

impl<A: Allocator, G: GrowthDirection> Stack<A, G> {
	pub const GROW_DIRECTION: GrowDirection = G::DIRECTION;

	pub fn new(size: usize) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::new_in(size, A::default())
	}

	pub fn new_in(size: usize, alloc: A) -> Result<Self, AllocError> {
		Ok(Self {
			affix: AffixAllocator::with_policy(FixedBufferAllocator::new_in(size, alloc)?, StackPolicy::new()),
		})
	}

	// pub fn from_raw_parts(storage: Storage<'static>, offset: Cell<usize>) -> Self {}
}

impl<A: Allocator, G: GrowthDirection> Stack<A, G> {
	#[inline]
	pub const fn capacity(&self) -> usize { self.affix.parent.capacity() }

	#[inline]
	pub fn offset(&self) -> usize { self.affix.parent.offset() }

	#[inline]
	pub fn remaining(&self) -> usize { self.affix.remaining() }

	pub const fn initial_offset(&self) -> usize {
		match Self::GROW_DIRECTION {
			GrowDirection::Forward => 0,
			GrowDirection::Backward => self.affix.parent.capacity(),
		}
	}

	#[inline]
	pub const fn as_ptr(&self) -> *const u8 { self.affix.parent.as_ptr() }

	#[inline]
	pub const fn as_mut_ptr(&mut self) -> *mut u8 { self.affix.parent.as_mut_ptr() }

	#[inline]
	const unsafe fn as_non_null(&self) -> NonNull<u8> { self.affix.parent.as_non_null() }
}

unsafe impl<A: Allocator, G: GrowthDirection> Allocator for Stack<A, G> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let previous_offset = self.affix.parent.offset();
		let ptr = self.affix.allocate(layout)?;
		self.affix.policy.previous_offset.set(previous_offset);
		Ok(ptr)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let previous_offset = self.affix.parent.offset();
		let ptr = self.affix.allocate_zeroed(layout)?;
		self.affix.policy.previous_offset.set(previous_offset);
		Ok(ptr)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let layout = self
			.affix
			.actual_layout(layout)
			.ok_or(AllocError)
			.expect("Invalid layout passed to deallocate");

		debug_assert!(self.affix.owns(ptr, layout), "Out of bounds memory address");

		// let user_data_offset_from_start =
		// 	unsafe { ptr.as_ptr().offset_from(self.parent.allocator().as_ptr()) as usize };
		// 			let block_start_offset = user_data_offset_from_start - user_data_offset;

		let start = unsafe { self.as_non_null() };
		let end = unsafe { start.byte_add(self.capacity()) };
		let cursor = unsafe { start.byte_add(self.offset()) };

		debug_assert!(
			match Self::GROW_DIRECTION {
				GrowDirection::Forward => ptr < cursor,
				GrowDirection::Backward => ptr > cursor,
			},
			"Double free detected"
		);

		let header = unsafe { self.affix.get_header_mut(ptr, layout) };
		match Self::GROW_DIRECTION {
			GrowDirection::Forward => {
				let ptr_offset = ptr.addr().get() - start.addr().get();
				// assert!(ptr_offset + layout.size() == self.offset(), "Out of order deallocation");

				// let previous_offset = cursor.addr().get() - header.padding() - start.addr().get();
				// if (previous_offset != header.previous_offset) {
				// 	assert(0 && "Out of order stack allocator free");
				// 	return;
				// }
			},
			GrowDirection::Backward => {
				let ptr_offset = end.addr().get() - ptr.addr().get();
				// ptr_offset + layout.size() == self.capacity() - self.offset(),
				// header.previous_offset

				// let previous_offset = end.addr().get() - (cursor.addr().get() + header.padding());
				// if (previous_offset != header.previous_offset) {
				// 	assert(0 && "Out of order stack allocator free");
				// 	return;
				// }
			},
		};

		assert!(
			self.affix.policy.previous_offset.get() == self.offset() - layout.size(),
			"Out of order deallocation"
		);

		unsafe { self.affix.parent.set_offset(self.affix.policy.previous_offset.get()) };
		self.affix.policy.previous_offset.set(header.previous_offset);

		// self.previous_offset.set(header.previous_offset);

		// let offset = self.offset.get();

		// let start = self.storage.as_non_null();
		// let end = unsafe { start.add(self.storage.capacity()) };
		// let cursor = unsafe { start.add(offset) };

		// debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");

		// if marker.is_none() {
		// 	unsafe {
		// 		let header = ptr.sub(Header::<Padding>::SIZE).cast::<Header<Padding>>().read();
		// 		log::info!(
		// 			"Header data: padding = {}, previous_offset = {}",
		// 			header.padding(),
		// 			header.previous_offset
		// 		);
		// 		let previous_offset = cursor.addr().get() - header.padding() - start.addr().get();
		// 		log::info!("previous_offset: {}", previous_offset);
		// 		assert!(header.previous_offset == previous_offset, "Out of order deallocation");

		// 		let old_offset = ptr.sub(header.padding()).offset_from(start) as usize;

		// 		log::debug_log_debug!("offset: {} - next_offset: {}", offset, old_offset);
		// 		self.previous_offset.set(header.previous_offset);
		// 	}
		// }

		// self.offset.set(self.previous_offset.get());
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.affix.resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.affix.resize_zeroed(ptr, layout, new_size) }
	}
}

impl<A: Allocator, G: GrowthDirection> Resettable for Stack<A, G> {
	#[inline]
	fn reset(&mut self, mode: ResetHint) -> Result<(), Unsupported> {
		self.affix.parent.reset(mode)?;
		self.affix.policy.previous_offset.set(self.initial_offset());
		// self.previous_offset.set(self.initial_offset());
		Ok(())
	}

	#[inline]
	unsafe fn reset_unchecked(&self, mode: ResetHint) -> Result<(), Unsupported> {
		unsafe { self.affix.parent.reset_unchecked(mode) }?;
		self.affix.policy.previous_offset.set(self.initial_offset());
		// self.previous_offset.set(self.initial_offset());
		Ok(())
	}
}

impl<A: Allocator, G: GrowthDirection> Markable for Stack<A, G> {
	type Marker = Marker;

	fn create_marker(&self) -> Self::Marker {
		Marker {
			offset: self.offset(),
			previous_offset: self.affix.policy.previous_offset.get(),
		}
	}

	unsafe fn reset_to_marker(&self, marker: Self::Marker) {
		debug_assert!(
			match Self::GROW_DIRECTION {
				GrowDirection::Forward => marker.offset <= self.offset(),
				GrowDirection::Backward => marker.offset >= self.offset(),
			},
			"Marker already expired"
		);

		info!(
			"Freeing to marker: offset = {}, previous_offset = {}",
			marker.offset, marker.previous_offset
		);

		unsafe { self.affix.parent.set_offset(marker.offset) };
		self.affix.policy.previous_offset.set(marker.previous_offset);
	}
}

impl<A: Allocator, G: GrowthDirection> Owning for Stack<A, G> {
	#[inline]
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool { self.affix.owns(ptr, layout) }
}

impl<A: Allocator, G: GrowthDirection> Usage for Stack<A, G> {
	#[inline]
	fn capacity(&self) -> usize { self.capacity() }

	#[inline]
	fn used(&self) -> usize { self.capacity() - self.remaining() }

	#[inline]
	fn remaining(&self) -> usize { self.remaining() }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StackPolicy<A, G: GrowthDirection> {
	pub previous_offset: Cell<usize>,
	_marker: PhantomData<(A, G)>,
}

impl<A, G: GrowthDirection> StackPolicy<A, G> {
	#[inline]
	pub const fn new() -> Self {
		Self {
			previous_offset: Cell::new(0),
			_marker: PhantomData,
		}
	}
}

impl<A, G: GrowthDirection> Default for StackPolicy<A, G> {
	#[inline]
	fn default() -> Self { Self::new() }
}

impl<A: Allocator, G: GrowthDirection> AffixPolicy for StackPolicy<A, G> {
	type Parent = FixedBufferAllocator<A, fixed_policies::Local, G>;

	type Header = Header;
	type Footer = ();

	fn create_header(&self, _parent: &Self::Parent, _ptr: NonNull<u8>, _layout: Layout) -> Self::Header {
		Header {
			data: (),
			previous_offset: self.previous_offset.get(),
		}
	}

	fn create_footer(&self, _parent: &Self::Parent, _ptr: NonNull<u8>, _layout: Layout) -> Self::Footer {}
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SmallStackPolicy<A, G: GrowthDirection> {
	_marker: PhantomData<(A, G)>,
	// #[cfg(debug_assertions)]
	// pub(super) debug_info: DebugInfo,
}

impl<A: Allocator, G: GrowthDirection> AffixPolicy for SmallStackPolicy<A, G> {
	type Parent = FixedBufferAllocator<A, fixed_policies::Local, G>;

	type Header = SmallHeader;

	type Footer = ();

	fn create_header(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Header {
		todo!();
	}

	fn create_footer(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Footer {
		todo!();
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Marker {
	pub previous_offset: usize,
	pub offset: usize,
}

// endregion: Stack

// region: SmallStack

// No debug info size: 40 bytes
pub struct SmallStack<S: AllocationStrategy = DefaultStrategy, A: Allocator = Global, G: GrowthDirection = GrowBackward>
{
	pub(super) storage: Storage<'static>,
	pub(super) offset: Cell<usize>,
	pub(super) previous_offset: Cell<usize>,

	// Differences between this composition vs our implementation:
	// - Our implementation would allow for better memory reuse since we store the padding we added for alignment
	// pub(super) parent: AffixAllocator<FixedBufferAllocator<A>, SmallHeader>,
	alloc: A,

	_marker: PhantomData<(S, G)>,

	#[cfg(debug_assertions)]
	pub(super) debug_info: DebugInfo,
}

impl<A: Allocator, S: AllocationStrategy, G: GrowthDirection> SmallStack<S, A, G> {
	const GROW_DIRECTION: GrowDirection = G::DIRECTION;
}

impl<S: AllocationStrategy, G: GrowthDirection> SmallStack<S, Global, G> {
	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	pub fn new(size: usize) -> Result<Self, AllocError> {
		Self::new_in(size, initial_offset(Self::GROW_DIRECTION, size), Global)
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	pub fn zeroed(size: usize) -> Result<Self, AllocError> { Self::zeroed_in(size, Global) }

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	#[must_use]
	pub fn uninit() -> Self {
		Self {
			storage: Storage::uninit(),
			offset: Cell::new(0),
			previous_offset: Cell::new(0),
			alloc: Global,

			// parent: AffixAllocator::with_init(FixedBufferAllocator::new(0).unwrap(), |_, _| todo!(), |_, _| ()),
			_marker: PhantomData,

			#[cfg(debug_assertions)]
			debug_info: DebugInfo {
				id: UNINIT_ID,
				first_init_location: None,
				stats: DebugStats::default(),
			},
		}
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline]
	pub unsafe fn init(&mut self, storage: Storage<'static>) {
		util::debug_assert!(
			self.debug_info.first_init_location.is_none(),
			"StackAllocator has already been initialized before in {}",
			self.debug_info.first_init_location.unwrap()
		);

		self.storage = storage;
		// self.offset.set(self.initial_offset());

		#[cfg(debug_assertions)]
		{
			self.debug_info.first_init_location.replace(Location::caller());
			self.debug_info.id = ID.fetch_add(1, Ordering::Relaxed);
		}
	}
}

impl<A: Allocator, S: AllocationStrategy, G: GrowthDirection> SmallStack<S, A, G> {
	#[cfg_attr(debug_assertions, track_caller)]
	#[inline(always)]
	pub fn new_in(size: usize, offset: usize, alloc: A) -> Result<Self, AllocError> {
		Self::new_in_impl(size, offset, alloc, false)
	}

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline(always)]
	pub fn zeroed_in(size: usize, alloc: A) -> Result<Self, AllocError> { Self::new_in_impl(size, 0, alloc, true) }

	#[cfg_attr(debug_assertions, track_caller)]
	#[inline(always)]
	fn new_in_impl(size: usize, offset: usize, parent: A, zeroed: bool) -> Result<Self, AllocError> {
		let layout = Layout::array::<u8>(size).unwrap();
		let ptr = match zeroed {
			true => parent.allocate_zeroed(layout)?,
			false => parent.allocate(layout)?,
		};

		let storage = unsafe { Storage::from_ptr(ptr.cast::<u8>(), ptr.len()) };
		let initial_offset = storage.initial_capacity(Self::GROW_DIRECTION);

		Ok(Self {
			storage,
			offset: Cell::new(offset),
			previous_offset: Cell::new(initial_offset),
			alloc: parent,
			// parent: AffixAllocator::with_init(FixedBufferAllocator::new_in(size, parent)?, |_, _| todo!(), |_, _| ()),
			_marker: PhantomData,

			#[cfg(debug_assertions)]
			debug_info: DebugInfo {
				id: UNINIT_ID,
				first_init_location: None,
				stats: DebugStats::default(),
			},
		})
	}
}

impl<A: Allocator, S: AllocationStrategy, G: GrowthDirection> SmallStack<S, A, G> {
	#[inline]
	pub const fn capacity(&self) -> usize { self.storage.capacity() }

	#[inline]
	pub const fn initial_offset(&self) -> usize { initial_offset(Self::GROW_DIRECTION, self.capacity()) }

	#[inline]
	pub const fn offset(&self) -> usize { self.offset.get() }

	#[inline]
	pub const fn remaining(&self) -> usize {
		match Self::GROW_DIRECTION {
			GrowDirection::Forward => self.capacity() - self.offset(),
			GrowDirection::Backward => self.offset(),
		}
	}

	#[inline]
	pub fn reset(&mut self) { self.offset.set(self.initial_offset()); }

	#[inline]
	const fn check_is_initialized(&self) {
		util::debug_assert!(self.is_initialized(), "StackAllocator has not been initialized");
	}

	#[inline]
	#[cfg(debug_assertions)]
	const fn is_initialized(&self) -> bool { self.debug_info.first_init_location.is_some() }
}

impl<A: Allocator, G: GrowthDirection> SmallStack<DefaultStrategy, A, G> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		self.check_is_initialized();
		debug_log_debug!("==== Allocating: {:?}", layout);

		// let ptr = match ZEROED {
		// 	true => self.parent.allocate(layout),
		// 	false => self.parent.allocate_zeroed(layout),
		// }?;

		// unsafe { self.parent.prefix(ptr).write(SmallHeader::new(0)) };

		let Ok((extended_layout, value_offset)) = Layout::new::<SmallHeader>().extend(layout) else {
			debug_warn!("Layout including header is too large");
			return Err(AllocError);
		};

		let start = self.storage.as_non_null();
		let cursor = unsafe { start.add(self.offset.get()) };

		let ptr = unsafe { NonNullExt::align_up(cursor, Alignment::from(extended_layout)).unwrap_unchecked() };
		let alignment_padding = ptr.addr().get() - cursor.addr().get();
		// As the padding is 8 bits (1 byte), the largest alignment that can
		// be used is 128 bytes but since alignment can't be less than 1, we can just say 256 is 0
		debug!("padding: {}", (alignment_padding + value_offset));
		if (alignment_padding + value_offset) > MAX_SMALL_PADDING {
			debug_warn!("Only padding up to 256 supported");
			return Err(AllocError);
		}

		let next_offset = unsafe { ptr.add(extended_layout.size()).byte_offset_from(start) } as usize;
		if next_offset > self.storage.capacity() {
			return Err(error::oom());
		}

		let ptr = unsafe {
			let ptr = ptr.add(value_offset);
			debug_assert!(mem::is_aligned_to(ptr.addr().get(), Alignment::from(layout)));
			ptr.sub(SmallHeader::SIZE)
				.cast::<SmallHeader>()
				.write(SmallHeader::new(alignment_padding));
			ptr
		};

		self.previous_offset.set(self.offset.replace(next_offset));

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.check_is_initialized();

		match (old_layout.size(), new_layout.size()) {
			(old_size, new_size) if old_size == new_size => {
				debug_log_debug!("Resizing to the same size is a no-op");
				Ok(NonNull::slice_from_raw_parts(ptr, old_size))
			},
			(_, 0) => {
				unsafe { self.deallocate(ptr, old_layout) };
				Ok(EMPTY_SLICE)
			},
			_ => {
				let offset = self.offset.get();

				let start = self.storage.as_non_null();
				let end = unsafe { start.add(self.storage.capacity()) };
				let cursor = unsafe { start.add(offset) };

				if !(start <= ptr && ptr < end) {
					return Err(error::out_of_bounds());
				}

				if ptr >= cursor {
					return Err(error::dangling_pointer());
				}

				let copy_size = old_layout.size().min(new_layout.size());
				let new_ptr = self.allocate(new_layout, zeroed)?;
				unsafe { new_ptr.cast::<u8>().copy_from(ptr, copy_size) };

				Ok(new_ptr)
			},
		}
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		self.check_is_initialized();

		debug_log_debug!("==== Deallocating: {:?}", layout);
		let ptr = ptr.as_ptr();

		let offset = self.offset.get();

		let start = self.storage.as_ptr();
		let end = unsafe { start.add(self.storage.capacity()) };
		let cursor = unsafe { start.add(offset) };

		debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");
		debug_assert!(ptr < cursor, "Double free detected");

		let Ok((_, value_offset)) = Layout::new::<SmallHeader>().extend(layout) else {
			return;
		};

		unsafe {
			let old_offset = match DEFAULT_VERSION {
				DefaultVersion::Aligned => {
					let header = ptr.sub(value_offset).cast::<SmallHeader>().read();
					ptr.sub(header.padding()).offset_from(start) as usize
				},
				DefaultVersion::Unaligned => {
					let header = ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>().read();
					// addr(ptr.sub(value_offset).sub(header.padding())) - addr(start)
					ptr.sub(value_offset).sub(header.padding()).offset_from(start) as usize
				},
			};

			debug_log_debug!("offset: {} - next_offset: {}", offset, old_offset);
			self.offset.set(old_offset);
			self.previous_offset.set(old_offset);

			// NOTE: previous_offset can't be set to the previous offset because the previous offset is not stored in the header
		}
	}
}

impl<A: Allocator, G: GrowthDirection> SmallStack<GingerBill, A, G> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		// As the padding is 8 bits (1 byte), the largest alignment that can
		// be used is 128 bytes but since alignment can't be less than 1, we can just say 256 is 0
		if layout.align() > MAX_SMALL_PADDING {
			debug_warn!("Only alignments up to 256 are supported");
			return Err(AllocError);
		}

		let offset = self.offset.get();
		let start = self.storage.as_non_null();
		let cursor = unsafe { start.add(offset) };

		let padding = calc_padding_with_header(
			cursor.addr().get(),
			unsafe { Alignment::new_unchecked(layout.align().max(SmallHeader::ALIGNMENT.as_usize())) },
			SmallHeader::SIZE,
		);
		let value_offset = unsafe { offset.unchecked_add(padding) };
		let next_offset = value_offset + layout.size();
		if next_offset > self.storage.capacity() {
			// log::debug_warn!(
			// 	"allocation {next_offset} would exceed buffer capacity {}",
			// 	self.buffer.len()
			// );
			// Stack allocator is out of memory
			return Err(error::oom());
		}

		debug_log_debug!(
			"extended_layout: {:?}",
			Layout::from_size_align(layout.size() + padding, layout.align()).unwrap()
		);
		debug_log_debug!("value_offset: {}", padding);

		let ptr = unsafe {
			let ptr = start.add(value_offset);
			ptr.sub(SmallHeader::SIZE)
				.cast::<SmallHeader>()
				.write(SmallHeader::new(padding));
			ptr
		};

		debug_assert!(NonNullExt::is_aligned_to(ptr, Alignment::from(layout)));

		if zeroed {
			unsafe { ptr.write_bytes(0, layout.size()) };
		}

		self.previous_offset.set(self.offset.replace(next_offset));

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let offset = self.offset.get();

		let start = self.storage.as_ptr();
		let end = unsafe { start.add(self.storage.capacity()) };
		let cursor = unsafe { start.add(offset) };

		let ptr = ptr.as_ptr();
		debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");
		debug_assert!(ptr < cursor, "Double free detected");

		unsafe {
			let header = ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>().read();
			let old_offset = ptr.sub(header.align_shift()).offset_from(start) as usize;

			debug_log_debug!("offset: {} - next_offset: {}", offset, old_offset);

			self.offset.set(old_offset);
			self.previous_offset.set(header.align_shift() + old_offset);
		}
	}
}

impl<A: Allocator, G: GrowthDirection> SmallStack<GameEngineArchitecture, A, G> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let offset = self.offset.get();

		let start = self.storage.as_non_null();
		let cursor = unsafe { start.add(offset) };

		let (ptr, curr_offset, next_offset) = match G::DIRECTION {
			GrowDirection::Forward => {
				let aligned_ptr =
					match unsafe { NonNullExt::align_up(cursor, Alignment::from(layout)).unwrap_unchecked() } {
						aligned_ptr if aligned_ptr == cursor => unsafe { aligned_ptr.add(layout.align()) },
						aligned_ptr => aligned_ptr,
					};

				let next_offset =
					unsafe { aligned_ptr.add(layout.size()).add(layout.align()) }.addr().get() - start.addr().get();
				if next_offset > self.storage.capacity() {
					return Err(error::oom());
				}

				let aligned_memory = aligned_ptr.addr().get();
				// As the padding is 8 bits (1 byte), the largest alignment that can
				// be used is 128 bytes but since alignment can't be less than 1, we can just say 256 is 0
				let padding = aligned_memory - cursor.addr().get();
				if padding > MAX_SMALL_PADDING {
					debug_warn!("Only padding up to {MAX_SMALL_PADDING} supported");
					return Err(AllocError);
				}

				unsafe {
					let header = aligned_ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>();
					header.write(SmallHeader::new(padding));
				}

				(aligned_ptr, aligned_memory - start.addr().get(), next_offset)
			},
			GrowDirection::Backward => {
				todo!();
			},
		};

		self.previous_offset.set(curr_offset);
		self.offset.set(next_offset);

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let _layout = layout;

		let ptr = ptr.as_ptr();
		let offset = self.offset.get();

		let start = self.storage.as_ptr();
		let end = unsafe { start.add(self.storage.capacity()) };
		debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");

		let cursor = unsafe { start.add(offset) };
		match G::DIRECTION {
			GrowDirection::Forward => {
				debug_assert!(ptr < cursor, "Double free detected");

				let header = unsafe { ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>().read() };
				let old_offset = unsafe { ptr.sub(header.align_shift()) } as usize - start as usize;

				self.offset.set(old_offset);
			},
			GrowDirection::Backward => {
				todo!();
			},
		}
	}
}

unsafe impl<A: Allocator, G: GrowthDirection> Allocator for SmallStack<DefaultStrategy, A, G> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}
}

unsafe impl<A: Allocator, G: GrowthDirection> Allocator for SmallStack<GingerBill, A, G> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }
}

unsafe impl<A: Allocator, G: GrowthDirection> Allocator for SmallStack<GameEngineArchitecture, A, G> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }
}

// endregion: SmallStack

const MAX_PADDING: usize = isize::MAX as usize;
const MAX_SMALL_PADDING: usize = 256;

trait StackHeader {
	const MAX_PADDING: usize;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header<Data = ()> {
	previous_offset: usize,
	data: Data,
}

impl Header<Padding> {
	pub const MAX_PADDING: usize = MAX_PADDING;

	#[inline(always)]
	pub const fn padding(&self) -> usize { self.data.padding() }
}

#[repr(transparent)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SmallHeader {
	padding: u8,
}

impl SmallHeader {
	pub const fn new(padding: usize) -> Self {
		Self {
			padding: (padding & 0xFF) as u8,
		}
	}

	const fn padding(&self) -> usize { self.padding as usize }

	const fn align_shift(&self) -> usize {
		match self.padding {
			0 => 256,
			padding => padding as usize,
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Padding {
	Align(NonZeroUsize),
	Max,
}

impl Padding {
	pub const fn new(align: usize) -> Self {
		match NonZeroUsize::new(align) {
			Some(align) => Self::Align(align),
			None => Self::Max,
		}
	}

	#[inline]
	const fn padding(&self) -> usize {
		match self {
			Self::Align(align) => align.get(),
			Self::Max => usize::MAX,
		}
	}
}

pub trait AllocationStrategy: private::Sealed {
	#[doc(hidden)]
	fn allocate() {}

	#[doc(hidden)]
	fn deallocate() {}

	#[doc(hidden)]
	fn resize() {}
}

pub struct DefaultStrategy {}
impl private::Sealed for DefaultStrategy {}
impl AllocationStrategy for DefaultStrategy {}

pub struct GingerBill {}
impl private::Sealed for GingerBill {}
impl AllocationStrategy for GingerBill {}

pub struct GameEngineArchitecture {}
impl private::Sealed for GameEngineArchitecture {}
impl AllocationStrategy for GameEngineArchitecture {}

enum DefaultVersion {
	Aligned,
	Unaligned,
}

const DEFAULT_VERSION: DefaultVersion = DefaultVersion::Unaligned;

pub trait Config {
	type S: AllocationStrategy;
	type G: GrowthDirection;
}

pub struct DefaultConfig;

impl Config for DefaultConfig {
	type S = DefaultStrategy;
	type G = GrowBackward;
}

pub mod double_ended {
	use super::*;

	#[cfg(test)]
	use saga_core::cell::UnsafeCell;
	use saga_core::{
		alloc::Layout,
		cell::Cell,
		num::NonZero,
		ops::{Deref, DerefMut},
		ptr::NonNull,
	};

	use saga_core::mem::{self, Alignment};

	use crate::{
		Allocator,
		EmptyAllocator,
		allocator::{
			AllocError,
			DEBUG_INIT,
			Global,
			policies::{GrowBackward, GrowForward},
			strategy::{fixed, stack},
		},
		util::try_err,
	};

	pub struct DoubleEndedStackComposed<A: Allocator = Global> {
		top: stack::Stack<EmptyAllocator, GrowForward>,
		bottom: stack::Stack<EmptyAllocator, GrowBackward>,

		alloc: A,
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct Cursor {
		pub offset: usize,
		pub previous_offset: usize,
	}

	#[derive(Debug)]
	pub struct DoubleEndedStack<A: Allocator = Global> {
		buffer: fixed::Storage<'static>,
		top: Cell<Cursor>,    // we allocate from the top, counting down
		bottom: Cell<Cursor>, // we allocate from the bottom, counting up

		alloc: A,
	}

	impl<A: Allocator> Drop for DoubleEndedStack<A> {
		fn drop(&mut self) {
			let layout = unsafe { Layout::from_size_align_unchecked(self.buffer.capacity(), 1) };
			unsafe { self.alloc.deallocate(self.buffer.as_non_null(), layout) };
		}
	}

	static_assertions::assert_impl_all!(DoubleEndedStack: Send);
	static_assertions::assert_not_impl_all!(DoubleEndedStack: Sync);

	impl<A: Allocator> DoubleEndedStack<A> {
		#[inline]
		pub fn new(capacity: usize) -> Result<Self, AllocError>
		where
			A: Default,
		{
			Self::new_in(capacity, A::default())
		}

		pub fn new_in(capacity: usize, alloc: A) -> Result<Self, AllocError> {
			let buffer = alloc.allocate(unsafe { Layout::from_size_align_unchecked(capacity, 1) })?;

			Ok(Self {
				buffer: fixed::Storage::from_slice_ptr(buffer),
				top: Cell::new(Cursor {
					offset: 0,
					previous_offset: 0,
				}),
				bottom: Cell::new(Cursor {
					offset: capacity,
					previous_offset: capacity,
				}),
				alloc,
				// top: stack::Stack::new_in(
				// 	capacity,
				// 	fixed::FixedBufferAllocator::from_buffer_in(buffer, EmptyAllocator),
				// )?,
				// bottom: stack::Stack::new_in(
				// 	capacity,
				// 	fixed::FixedBufferAllocator::from_buffer_in(buffer, EmptyAllocator),
				// )?,
			})
		}
	}

	/// To actually use the double-ended stack, it must be split into two separate allocators.
	/// This is done to ensure that allocations from the top and bottom do not interfere with each other.
	/// This is also the reason why this is the only public method on the `DoubleEndedStack` struct.
	impl<A: Allocator> DoubleEndedStack<A> {
		#[inline]
		pub const fn split<'a>(&'a mut self) -> (Top<'a, A>, Bottom<'a, A>) {
			(Top { stack: self }, Bottom { stack: self })
		}
	}

	impl<A: Allocator> DoubleEndedStack<A> {
		#[inline]
		const fn capacity(&self) -> usize { self.buffer.capacity() }

		#[inline]
		const fn remaining(&self) -> usize { self.bottom.get().offset - self.top.get().offset }

		#[inline(always)]
		const fn as_ptr(&self) -> *mut u8 { self.buffer.as_ptr() }

		#[inline(always)]
		const fn as_non_null(&self) -> NonNull<u8> { self.buffer.as_non_null() }

		// region: Allocator impl

		#[inline]
		fn allocate(&self, layout: Layout, direction: GrowDirection) -> Result<NonNull<[u8]>, AllocError> {
			if layout.size() > self.remaining() {
				return Err(AllocError);
			}

			let size = layout.size();

			let state = match direction {
				GrowDirection::Forward => self.top.get(),
				GrowDirection::Backward => self.bottom.get(),
			};

			let start = self.as_non_null();
			let cursor = unsafe { start.add(state.offset) };

			let data = match direction {
				GrowDirection::Forward => {
					let aligned_ptr =
						unsafe { NonNullExt::align_up(cursor, Alignment::from_layout(&layout)).unwrap_unchecked() };
					let offset = (aligned_ptr.addr().get()) - (start.addr().get());
					let next_offset = try_err!(offset.checked_add(size), "overflow");

					if next_offset > self.capacity() {
						return Err(error::oom());
					}

					self.top.set(Cursor {
						offset: next_offset,
						previous_offset: state.offset,
					});

					aligned_ptr
				},
				GrowDirection::Backward => {
					let end = unsafe { start.add(self.capacity()) }.addr().get();
					let aligned_ptr =
						unsafe { NonNullExt::align_down(cursor.sub(size), Alignment::from_layout(&layout)) }
							.ok_or(AllocError)?;

					if aligned_ptr.addr().get() < (start.addr().get()) {
						return Err(error::oom());
					}

					self.bottom.set(Cursor {
						offset: self.capacity() - (end - (aligned_ptr.addr().get())),
						previous_offset: state.offset,
					});

					aligned_ptr
				},
			};

			Ok(NonNull::slice_from_raw_parts(data, layout.size()))
		}

		#[inline]
		unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
			todo!("implement resize for DoubleEndedStackAllocator")
		}

		#[inline]
		unsafe fn reallocate(
			&self,
			ptr: NonNull<u8>,
			old_layout: Layout,
			new_layout: Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			todo!("implement resize for DoubleEndedStackAllocator")
		}

		#[inline]
		unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout, direction: GrowDirection) {
			// do nothing, we can only reset
		}

		// endregion: Allocator impl
	}

	pub struct Top<'a, A: Allocator> {
		stack: &'a DoubleEndedStack<A>,
	}

	impl<'a, A: Allocator> Top<'a, A> {
		#[inline]
		pub const fn stack(&self) -> &DoubleEndedStack<A> { self.stack }

		#[inline]
		pub const fn offset(&self) -> usize { self.stack.top.get().offset }
	}

	unsafe impl<A: Allocator> Allocator for Top<'_, A> {
		#[inline]
		fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			self.stack.allocate(layout, GrowDirection::Forward)
		}

		#[inline]
		unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
			unsafe { self.stack.deallocate(ptr, layout, GrowDirection::Forward) }
		}

		#[inline]
		unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
			unsafe { self.stack.resize(ptr, layout, new_size) }
		}
	}

	impl<A: Allocator> Markable for Top<'_, A> {
		type Marker = super::Marker;

		#[inline]
		fn create_marker(&self) -> Self::Marker {
			let state = self.stack.top.get();

			Self::Marker {
				offset: state.offset,
				previous_offset: state.previous_offset,
			}
		}

		#[inline]
		unsafe fn reset_to_marker(&self, marker: Self::Marker) {
			debug_assert!(marker.offset <= self.stack.top.get().offset);

			self.stack.top.set(Cursor {
				offset: marker.offset,
				previous_offset: marker.previous_offset,
			});
		}
	}

	impl<A: Allocator> Resettable for Top<'_, A> {
		#[inline]
		unsafe fn reset_unchecked(&self, _mode: ResetHint) -> Result<(), Unsupported> {
			// let ResetMode::Release = _mode else { return Err(Unsupported) };

			self.stack.top.set(Cursor {
				offset: 0,
				previous_offset: 0,
			});

			Ok(())
		}
	}

	impl<A: Allocator> Usage for Top<'_, A> {
		#[inline]
		fn capacity(&self) -> usize { self.stack.capacity() - self.stack.bottom.get().offset }

		#[inline]
		fn used(&self) -> usize { self.stack.top.get().offset }

		#[inline]
		fn remaining(&self) -> usize {
			self.stack.capacity() - self.stack.bottom.get().offset - self.stack.top.get().offset
		}
	}

	pub struct Bottom<'a, A: Allocator> {
		stack: &'a DoubleEndedStack<A>,
	}

	impl<'a, A: Allocator> Bottom<'a, A> {
		#[inline]
		pub const fn stack(&self) -> &DoubleEndedStack<A> { self.stack }

		#[inline]
		pub const fn offset(&self) -> usize { self.stack.bottom.get().offset }
	}

	unsafe impl<A: Allocator> Allocator for Bottom<'_, A> {
		#[inline]
		fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			self.stack.allocate(layout, GrowDirection::Backward)
		}

		#[inline]
		unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
			unsafe { self.stack.deallocate(ptr, layout, GrowDirection::Backward) };
		}

		unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
			unsafe { self.stack.resize(ptr, layout, new_size) }
		}
	}

	impl<A: Allocator> Markable for Bottom<'_, A> {
		type Marker = super::Marker;

		#[inline]
		fn create_marker(&self) -> Self::Marker {
			let state = self.stack.bottom.get();

			Self::Marker {
				offset: state.offset,
				previous_offset: state.previous_offset,
			}
		}

		#[inline]
		unsafe fn reset_to_marker(&self, marker: Self::Marker) {
			debug_assert!(marker.offset <= self.stack.bottom.get().offset);

			self.stack.bottom.set(Cursor {
				offset: marker.offset,
				previous_offset: marker.previous_offset,
			});
		}
	}

	impl<A: Allocator> Resettable for Bottom<'_, A> {
		#[inline]
		unsafe fn reset_unchecked(&self, _mode: ResetHint) -> Result<(), Unsupported> {
			// let ResetMode::Release = _mode else { return Err(Unsupported) };
			self.stack.bottom.set(Cursor {
				offset: 0,
				previous_offset: 0,
			});

			Ok(())
		}
	}

	impl<A: Allocator> Usage for Bottom<'_, A> {
		#[inline]
		fn capacity(&self) -> usize { self.stack.capacity() - self.stack.top.get().offset }

		#[inline]
		fn used(&self) -> usize { self.stack.bottom.get().offset }

		#[inline]
		fn remaining(&self) -> usize {
			self.stack.capacity() - self.stack.bottom.get().offset - self.stack.top.get().offset
		}
	}

	// region: Owned

	pub struct OwnedTop<A: Allocator + 'static> {
		alloc: NonNull<DoubleEndedStack<A>>,
		inner: Top<'static, A>,
	}

	impl<A: Allocator + 'static> Drop for OwnedTop<A> {
		fn drop(&mut self) { unsafe { alloc::rc::Rc::from_raw(self.alloc.as_ptr()) }; }
	}

	impl<A: Allocator> Deref for OwnedTop<A> {
		type Target = Top<'static, A>;

		#[inline]
		fn deref(&self) -> &Self::Target { &self.inner }
	}

	impl<A: Allocator> DerefMut for OwnedTop<A> {
		#[inline]
		fn deref_mut(&mut self) -> &mut Self::Target { &mut self.inner }
	}

	pub struct OwnedBottom<A: Allocator + 'static> {
		alloc: NonNull<DoubleEndedStack<A>>,
		inner: Bottom<'static, A>,
	}

	impl<A: Allocator + 'static> Drop for OwnedBottom<A> {
		fn drop(&mut self) { unsafe { alloc::rc::Rc::from_raw(self.alloc.as_ptr()) }; }
	}

	fn owned<'a, A>(capacity: usize) -> Result<(OwnedTop<A>, OwnedBottom<A>), AllocError>
	where
		A: Allocator + Default + 'a,
	{
		owned_in(capacity, A::default())
	}

	fn owned_in<'a, A: Allocator + 'a>(capacity: usize, alloc: A) -> Result<(OwnedTop<A>, OwnedBottom<A>), AllocError> {
		let mut stack = ::alloc::rc::Rc::new(DoubleEndedStack::<A>::new_in(capacity, alloc)?);

		let unsafe_stack = unsafe {
			core::mem::transmute::<&mut DoubleEndedStack<A>, &'static mut DoubleEndedStack<A>>(
				::alloc::rc::Rc::get_mut(&mut stack).unwrap_unchecked(),
			)
		};

		let (top, bottom) = unsafe_stack.split();

		Ok((
			OwnedTop {
				alloc: unsafe { NonNull::new_unchecked(alloc::rc::Rc::into_raw(stack.clone()).cast_mut()) },
				inner: top,
			},
			OwnedBottom {
				alloc: unsafe { NonNull::new_unchecked(alloc::rc::Rc::into_raw(stack.clone()).cast_mut()) },
				inner: bottom,
			},
		))
	}

	// endregion: Owned

	#[cfg(test)]
	mod test {
		use crate::{
			allocator::{Allocator, AllocatorExt, DoubleEndedStackAllocator},
			try_alloc,
		};

		use crate::*;

		use saga_core::ops::Deref;

		#[repr(C, align(16))]
		#[derive(Debug, Clone, PartialEq)]
		struct Vec3([f32; 3]);

		impl Vec3 {
			pub fn new(value: impl Into<[f32; 3]>) -> Self { Self(value.into()) }

			#[allow(unused)]
			pub fn new_in(value: impl Into<[f32; 3]>, allocator: &impl Allocator) -> Result<NonNull<Self>, AllocError> {
				try_alloc!(allocator, Self(value.into()))
			}
		}

		impl Deref for Vec3 {
			type Target = [f32; 3];

			fn deref(&self) -> &Self::Target { &self.0 }
		}

		#[cfg(feature = "")]
		#[test]
		fn double_ended_stack_allocator_test() {
			const SIZE: usize = Bytes::KiB(10).as_bytes();

			let mut allocator = DoubleEndedStack::<Global>::new(SIZE).unwrap();
			let (top, bottom) = allocator.split();

			let dyn_allocator: &dyn Allocator = &bottom;

			let start_marker = bottom.marker();
			// assert_eq!(
			// 	start_marker,
			// 	BottomMarker(stack::Marker::new(
			// 		SIZE,
			// 		SIZE,
			// 		todo!() // if cfg!(debug_assertions) { allocator.id } else { 0 }
			// 	))
			// );

			let test = unsafe { bottom.alloc_with([1.0_f32, 2.0, 3.0, 4.0]).unwrap().as_mut() };
			let test_dyn = unsafe { dyn_allocator.alloc_with([1.0_f32, 2.0, 3.0, 4.0]).unwrap().as_mut() };

			let current_marker = bottom.marker();
			// assert_eq!(
			// 	current_marker,
			// 	BottomMarker(stack::Marker::new(
			// 		SIZE - (core::mem::size_of::<[f32; 4]>() * 2),
			// 		SIZE - (core::mem::size_of::<[f32; 4]>() * 2),
			// 		todo!() // if cfg!(debug_assertions) { allocator.id } else { 0 }
			// 	))
			// );

			assert_eq!(test.as_ptr() as usize % 4, 0);
			assert_eq!(test, &[1.0_f32, 2.0, 3.0, 4.0]);
			assert_eq!(test_dyn, &[1.0_f32, 2.0, 3.0, 4.0]);

			let test = unsafe { bottom.alloc_with(1u32).unwrap().as_ref() };
			assert_eq!((test as *const u32 as usize) % 4, 0);
			assert_eq!(*test, 1u32);

			let test = unsafe { Vec3::new_in([1.0, 2.0, 3.0], &bottom).unwrap().as_ref() };
			assert!(test.as_ptr() as usize % 16 == 0);
			assert!(test == &Vec3::new([1.0, 2.0, 3.0]));

			assert_eq!(top.offset(), 0);
			// assert_eq!(
			// 	allocator.top_marker(),
			// 	TopMarker(stack::Marker::new(
			// 		0,
			// 		0,
			// 		todo!() // if cfg!(debug_assertions) { allocator.id } else { 0 }
			// 	))
			// );

			assert_ne!(bottom.offset(), bottom.stack().capacity());
			// assert_eq!(
			// 	allocator.bottom_marker(),
			// 	BottomMarker(stack::Marker::new(
			// 		allocator.bottom_offset.get(),
			// 		allocator.bottom_offset.get(),
			// 		todo!() // if cfg!(debug_assertions) { allocator.id } else { 0 }
			// 	))
			// );

			// bottom.free_to_marker(start_marker);

			assert_eq!(top.offset(), 0);
			assert_eq!(bottom.offset(), bottom.stack().capacity());
		}
	}

	#[cfg(test)]
	#[allow(clippy::all)]
	unsafe fn get_mut(ptr: &UnsafeCell<[u8]>) -> &mut [u8] { unsafe { &mut *ptr.get() } }

	#[cfg(test)]
	fn test_get_mut() {
		let buffer = UnsafeCell::new([0u8; 1024]);
		let slice = unsafe { get_mut(&buffer) };
		assert_eq!(slice.len(), 1024);
	}
}

mod __private {
	pub trait Sealed {}
}

#[cfg(test)]
mod tests {
	use super::*;

	type Header = super::Header<Padding>;

	use saga_core::{cell::RefCell, mem::MaybeUninit};

	use glam::{Vec3, Vec3A};

	use saga_core::{defer, mem::Bytes};

	// use test_log::test;

	use crate::{
		allocator::{AllocatorExt, policies::GrowForward},
		boxed::Box,
		try_alloc,
		util::ScopeGuard,
	};

	fn engine_architecture_alloc_aligned(layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		use crate::util;

		println!("allocated size: {}", layout.size() + layout.align());
		println!("pad to align: {}", layout.pad_to_align().size());
		println!("align: {}", layout.align());

		let alloc_layout = Layout::array::<u8>(layout.size() + layout.align()).unwrap();
		let ptr = NonNull::new(unsafe { alloc::alloc::alloc(alloc_layout) }).ok_or(AllocError)?;
		let guard = ScopeGuard::new((), move |_| unsafe {
			alloc::alloc::dealloc(ptr.as_ptr(), alloc_layout);
		});

		let aligned_ptr = match unsafe { NonNullExt::align_up(ptr, Alignment::from(layout)).unwrap_unchecked() } {
			aligned_ptr if aligned_ptr == ptr => {
				// Memory is already aligned but we need space for the header so we shift the pointer for the data by the layouts alignment so it stays properly aligned
				unsafe { aligned_ptr.add(layout.align()) }
			},
			aligned_ptr => aligned_ptr,
		};

		let shift = aligned_ptr.addr().get() - ptr.addr().get();
		if !(shift > 0 && shift <= 256) {
			debug_assert!(shift > 0 && shift <= 256, "Only alignments up to 256 are supported");
			return Err(AllocError);
		}
		println!("shift: {}", shift);
		unsafe {
			aligned_ptr
				.sub(SmallHeader::SIZE)
				.cast::<SmallHeader>()
				.write(SmallHeader::new(shift));
		}

		core::mem::forget(guard);

		Ok(NonNull::slice_from_raw_parts(aligned_ptr, layout.size()))
	}

	unsafe fn dealloc_aligned(ptr: NonNull<u8>, layout: Layout) {
		let aligned_memory = ptr.as_ptr();
		let header = unsafe { aligned_memory.sub(SmallHeader::SIZE).cast::<SmallHeader>().read() };
		let raw_memory = unsafe { aligned_memory.sub(header.align_shift()) };
		unsafe {
			alloc::alloc::dealloc(
				raw_memory,
				Layout::from_size_align_unchecked(layout.size() + layout.align(), core::mem::align_of::<u8>()),
			);
		}
	}

	#[allow(unused)]
	#[repr(align(256))]
	struct Align256([f32; 4 * 4]);

	#[allow(unused)]
	#[repr(align(512))]
	struct Align512([i64; 8]);

	#[allow(unused)]
	#[repr(align(1024))]
	struct Align1024([i64; 8]);

	#[test]
	fn stack_allocator_test() {
		test_log::env_logger::init();

		let allocator = &Stack::<Global>::new(Bytes::GiB(1).as_bytes()).unwrap();

		let test = unsafe { allocator.alloc_with([1.0_f32, 2.0, 3.0, 4.0]).unwrap().as_ref() };
		assert_eq!(test, &[1.0_f32, 2.0, 3.0, 4.0]);

		let test = try_alloc!(allocator, [1.0_f32, 2.0, 3.0, 4.0]).unwrap();
		assert_eq!(test.as_ptr().addr() % 4, 0);
		assert_eq!(unsafe { test.read() }, [1.0_f32, 2.0, 3.0, 4.0]);

		let test = try_alloc!(allocator, 1u32).unwrap();
		assert_eq!(test.as_ptr().addr() % 4, 0);
		assert_eq!(unsafe { test.read() }, 1u32);

		let test = try_alloc!(allocator, Vec3A::from([1.0, 2.0, 3.0])).unwrap();
		assert!(test.as_ptr().addr() % 16 == 0);
		assert_eq!(unsafe { test.read() }, Vec3A::from([1.0, 2.0, 3.0]));
	}

	#[test]
	fn test_valid_aligned_alloc() {
		// println!("{}", 2usize.pow(8 * (size_of::<u8>() as u32) - 1));
		// println!("{}", 2usize.pow(8 * (size_of::<u16>() as u32) - 1));
		// println!("{}", 2usize.pow(8 * (size_of::<u32>() as u32) - 1));
		// println!("{}", 2usize.pow(8 * (size_of::<u64>() as u32) - 1));
		// println!("{}", 2usize.pow(8 * (size_of::<usize>() as u32) - 1));

		fn is_aligned<T>(ptr: NonNull<T>, align: usize) -> bool {
			let ptr = ptr.as_ptr() as usize;
			ptr & (align - 1) == 0
			// ptr % align == 0
		}

		let layout = Layout::new::<[u8; 10]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		assert!(is_aligned(ptr.cast::<u8>(), layout.align()));
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
		println!();

		let layout = Layout::new::<[i32; 10]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		assert!(is_aligned(ptr.cast::<u8>(), layout.align()));
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
		println!();

		let layout = Layout::new::<[u64; 10]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		assert!(is_aligned(ptr.cast::<u8>(), layout.align()));
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
		println!();

		#[cfg(target_arch = "x86_64")]
		{
			let layout = Layout::new::<[core::arch::x86_64::__m512i; 10]>();
			let ptr = engine_architecture_alloc_aligned(layout).unwrap();
			assert!(is_aligned(ptr.cast::<u8>(), layout.align()));
			defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
			println!();
		}

		let layout = Layout::new::<[Align256; 3]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		assert!(is_aligned(ptr.cast::<u8>(), layout.align()));
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
		println!();

		// allocated size: 11
		// shift: 1
		// allocated size: 88
		// shift: 8
		// allocated size: 704
		// shift: 64
		// allocated size: 1024
		// shift: 160
	}

	#[test]
	#[should_panic]
	fn test_invalid_alignment() {
		let layout = Layout::new::<[Align512; 10]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });

		let layout = Layout::new::<[Align1024; 10]>();
		let ptr = engine_architecture_alloc_aligned(layout).unwrap();
		defer!(unsafe { dealloc_aligned(ptr.cast(), layout) });
	}

	#[test]
	fn test_small_stack_alloc_aligned() {
		let offset = RefCell::new(0);
		let prev_offset = RefCell::new(0);
		let mut buffer = unsafe { MaybeUninit::<[MaybeUninit<u8>; 5_000]>::uninit().assume_init() };
		let buffer_ptr = NonNull::from(buffer.as_mut_slice());

		let layout = Layout::new::<[u8; 10]>();
		let ptr = small_stack_alloc_v2::<GrowForward>(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast(),
				layout,
			)
		});

		let layout = Layout::new::<[i32; 100]>();
		let ptr = small_stack_alloc_v2::<GrowForward>(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast(),
				layout,
			)
		});

		let layout = Layout::new::<[u64; 10]>();
		let ptr = small_stack_alloc_v2::<GrowForward>(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast(),
				layout,
			)
		});

		let layout = Layout::new::<[u128; 4]>();
		let ptr = small_stack_alloc_v2::<GrowForward>(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast(),
				layout,
			)
		});

		#[cfg(target_arch = "x86_64")]
		{
			let layout = Layout::new::<[core::arch::x86_64::__m512i; 10]>();
			let ptr = small_stack_alloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				layout,
			)
			.unwrap();
			defer!(unsafe {
				small_stack_dealloc_v2::<GrowForward>(
					buffer_ptr,
					&mut offset.borrow_mut(),
					&mut prev_offset.borrow_mut(),
					ptr.cast(),
					layout,
				)
			});
		}

		let layout = Layout::new::<Align256>();
		let ptr = small_stack_alloc_v2::<GrowForward>(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc_v2::<GrowForward>(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast(),
				layout,
			)
		});
	}

	#[test]
	fn test_ginger_impl() {
		log::debug!("test_ginger_impl");

		let offset = RefCell::new(0);
		let prev_offset = RefCell::new(0);
		let mut buffer = unsafe { MaybeUninit::<[MaybeUninit<u8>; 5_000]>::uninit().assume_init() };
		let buffer_ptr = NonNull::slice_from_raw_parts(NonNull::from(buffer.as_mut_slice()).cast::<u8>(), buffer.len());

		let layout = Layout::new::<[u8; 10]>();
		let ptr = small_stack_alloc(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast::<u8>(),
				layout,
			)
		});

		let layout = Layout::new::<[i32; 100]>();
		let ptr = small_stack_alloc(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast::<u8>(),
				layout,
			)
		});

		let layout = Layout::new::<[u64; 10]>();
		let ptr = small_stack_alloc(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast::<u8>(),
				layout,
			)
		});

		let layout = Layout::new::<[u128; 4]>();
		let ptr = small_stack_alloc(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast::<u8>(),
				layout,
			)
		});

		#[cfg(target_arch = "x86_64")]
		{
			let layout = Layout::new::<[core::arch::x86_64::__m512i; 10]>();
			let ptr = small_stack_alloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				layout,
			)
			.unwrap();
			defer!(unsafe {
				small_stack_dealloc(
					buffer_ptr,
					&mut offset.borrow_mut(),
					&mut prev_offset.borrow_mut(),
					ptr.cast::<u8>(),
					layout,
				)
			});
		}

		let layout = Layout::new::<Align256>();
		let ptr = small_stack_alloc(
			buffer_ptr,
			&mut offset.borrow_mut(),
			&mut prev_offset.borrow_mut(),
			layout,
		)
		.unwrap();
		defer!(unsafe {
			small_stack_dealloc(
				buffer_ptr,
				&mut offset.borrow_mut(),
				&mut prev_offset.borrow_mut(),
				ptr.cast::<u8>(),
				layout,
			)
		});
	}

	#[test]
	fn test_small_stack_alloc_default_strategy() {
		log::debug!("test_small_stack_alloc_default_strategy");

		let mut buffer = unsafe { MaybeUninit::<[MaybeUninit<u8>; 5_000]>::uninit().assume_init() };

		let allocator = (&SmallStack::<DefaultStrategy, _, GrowForward>::new(10_000).unwrap()) as &dyn Allocator;

		let layout = Layout::new::<[u8; 10]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });

		let layout = Layout::new::<[i32; 100]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });

		let layout = Layout::new::<[u64; 10]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });

		let layout = Layout::new::<[u128; 4]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });

		#[cfg(target_arch = "x86_64")]
		{
			let layout = Layout::new::<[core::arch::x86_64::__m512i; 10]>();
			let ptr = allocator.allocate(layout).unwrap();
			defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });
		}

		// let layout = Layout::new::<Align256>();
		// let ptr = allocator.allocate(layout).unwrap();
		// defer!(unsafe { allocator.deallocate(ptr.cast(), layout) });

		println!();
	}

	fn small_stack_alloc(
		buffer: NonNull<[u8]>,
		offset: &mut usize,
		previous_offset: &mut usize,

		layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		// As the padding is 8 bits (1 byte), the largest alignment that can
		// be used is 128 bytes but since alignment can't be less than 1, we can just say 256 is 0
		if layout.align() > MAX_SMALL_PADDING {
			debug_assert!(true, "Only alignments up to 256 are supported");
			return Err(AllocError);
		}

		let current_offset = *offset;
		let start = buffer.cast::<u8>();
		let cursor = unsafe { start.add(current_offset) };

		let padding = calc_padding_with_header(cursor.addr().get(), Alignment::from(layout), SmallHeader::SIZE);
		let value_offset = unsafe { current_offset.unchecked_add(padding) };
		let next_offset = value_offset + layout.size();
		if next_offset > buffer.len() {
			// Stack allocator is out of memory
			return Err(AllocError);
		}

		log::debug_log_debug!(
			"extended_layout: {:?}",
			Layout::from_size_align(layout.size() + padding, layout.align()).unwrap()
		);
		log::debug_log_debug!("value_offset: {}", padding);

		let ptr = unsafe {
			let ptr = start.add(value_offset);
			debug_assert!(mem::is_aligned_to(ptr.addr().get(), Alignment::from(layout)));
			ptr.sub(SmallHeader::SIZE)
				.cast::<SmallHeader>()
				.write_unaligned(SmallHeader::new(padding));
			ptr
		};

		*previous_offset = *offset;
		*offset = next_offset; // offset + padding + size

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn small_stack_dealloc(
		buffer: NonNull<[u8]>,
		offset: &mut usize,
		stack_previous_offset: &mut usize,

		ptr: NonNull<u8>,
		layout: Layout,
	) {
		let start = buffer.cast::<u8>().as_ptr();
		let end = unsafe { start.add(buffer.len()) };
		let cursor = unsafe { start.add(*offset) };

		let ptr = ptr.as_ptr();
		debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");
		debug_assert!(ptr < cursor, "Double free detected");
		// (if ptr >= cursor { return } else { () });
		// let false = ptr >= cursor else { return };

		unsafe {
			let header = ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>().read_unaligned();
			let old_offset = ptr.sub(header.align_shift()) as usize - start as usize;

			log::debug_log_debug!("offset: {} - next_offset: {}", *offset, old_offset);

			*offset = old_offset;
			*stack_previous_offset = header.align_shift() + old_offset;
		}
	}

	unsafe fn small_stack_resize<const GROW: bool>(
		buffer: NonNull<[u8]>,
		offset: &mut usize,
		stack_previous_offset: &mut usize,

		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		match (old_layout.size(), new_layout.size()) {
			(old_size, new_size) if old_size == new_size => {
				log::debug_log_debug!("Resizing to the same size is a no-op");
				Ok(NonNull::slice_from_raw_parts(ptr, new_size))
			},
			(_, 0) => {
				unsafe { small_stack_dealloc(buffer, offset, stack_previous_offset, ptr, old_layout) };
				Ok(EMPTY_SLICE)
			},
			_ => {
				let start = buffer.cast::<u8>();
				let end = unsafe { start.add(buffer.len()) };
				let cursor = unsafe { start.add(*offset) };

				if !(start <= ptr && ptr < end) {
					// log::debug_warn!("Out of bounds memory address passed to stack allocator (resize)");
					return Err(error::out_of_bounds());
				}

				if ptr >= cursor {
					// log::debug_warn!("Pointer is either dangling or allocated by another allocator");
					return Err(error::dangling_pointer());
				}

				let copy_size = old_layout.size().min(new_layout.size());
				let new_ptr = small_stack_alloc(buffer, offset, stack_previous_offset, new_layout)?;
				unsafe { new_ptr.cast::<u8>().copy_from(ptr, copy_size) };

				Ok(new_ptr)
			},
		}
	}

	fn stack_alloc<G: policies::GrowthDirection>(
		buffer: NonNull<[MaybeUninit<u8>]>,
		offset: &mut usize,
		previous_offset: &mut usize,

		layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		// println!("offset: {}", *offset);
		// println!("previous_offset: {}", *previous_offset);
		let current_offset = *offset;
		let start = buffer.cast::<u8>();

		let cursor = start.addr().get() + current_offset;
		let padding = calc_padding_with_header(
			cursor,
			unsafe { Alignment::new_unchecked(layout.align().max(Header::ALIGNMENT.as_usize())) },
			Header::SIZE,
		);

		if padding > MAX_PADDING {
			log::debug_log_debug!("Only padding up to {MAX_PADDING} supported");
			return Err(AllocError);
		}

		let next_offset = current_offset + padding + layout.size();
		if next_offset > buffer.len() {
			// Stack allocator is out of memory
			return Err(AllocError);
		}

		let ptr = unsafe {
			let ptr = start.add(current_offset + padding);
			ptr.sub(Header::SIZE).cast::<Header>().write_unaligned(Header {
				data: Padding::new(padding),
				previous_offset: *previous_offset,
			});
			ptr
		};

		*previous_offset = *offset;
		*offset = next_offset; // offset + padding + size

		#[cfg(test)]
		println!("allocated size: {}", *offset - *previous_offset);

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn stack_dealloc<G: policies::GrowthDirection>(
		buffer: NonNull<[MaybeUninit<u8>]>,
		offset: &mut usize,
		stack_previous_offset: &mut usize,

		ptr: NonNull<[u8]>,
		layout: Layout,
	) {
		let _layout = layout;
		let ptr = ptr.cast::<u8>();

		let start = buffer.cast::<u8>();
		let end = unsafe { start.add(buffer.len()) };
		let cursor = unsafe { start.add(*offset) };

		debug_assert!(ptr >= start && ptr < end, "Out of bounds memory address");

		// Allow double frees
		if ptr >= cursor {
			return;
		}

		unsafe {
			let header = ptr.sub(Header::SIZE).cast::<Header>().read_unaligned();
			let padding = header.padding();

			let prev_offset = ptr.as_ptr() as usize - padding - start.as_ptr() as usize;
			if prev_offset != header.previous_offset {
				panic!("Out of order stack allocator free");
			}

			*offset = *stack_previous_offset;
			*stack_previous_offset = header.previous_offset;
		}
	}

	/// Copy from Game Engine Architecture 3rd Edition
	fn small_stack_alloc_v2<G: policies::GrowthDirection>(
		buffer: NonNull<[MaybeUninit<u8>]>,
		offset: &mut usize,
		previous_offset: &mut usize,

		layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let start_ptr = buffer.cast::<u8>();
		let cursor = unsafe { start_ptr.add(*offset) };

		let (ptr, curr_offset, next_offset) = match G::DIRECTION {
			GrowDirection::Forward => {
				let aligned_ptr =
					match unsafe { NonNullExt::align_up(cursor, Alignment::from(layout)).unwrap_unchecked() } {
						aligned_memory if aligned_memory == cursor => unsafe { aligned_memory.add(layout.align()) },
						aligned_memory => aligned_memory,
					};

				let next_offset =
					unsafe { aligned_ptr.add(layout.size()).add(layout.align()) }.addr().get() - start_ptr.addr().get();
				if next_offset > buffer.len() {
					debug_assert!(true, "Stack allocator is OOM");
					return Err(AllocError);
				}

				let aligned_memory = aligned_ptr.addr().get();
				// As the padding is 8 bits (1 byte), the largest alignment that can
				// be used is 128 bytes but since alignment can't be less than 1, we can just say 256 is 0
				let padding = aligned_memory - cursor.addr().get();
				if padding > MAX_SMALL_PADDING {
					debug_assert!(true, "Only padding up to {MAX_SMALL_PADDING} supported");
					return Err(AllocError);
				}

				unsafe {
					let header = aligned_ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>();
					header.write(SmallHeader::new(padding));
				}

				(aligned_ptr, aligned_memory - start_ptr.addr().get(), next_offset)
			},
			GrowDirection::Backward => {
				todo!();
			},
		};

		*previous_offset = curr_offset;
		*offset = next_offset;

		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}

	unsafe fn small_stack_dealloc_v2<G: policies::GrowthDirection>(
		buffer: NonNull<[MaybeUninit<u8>]>,
		offset: &mut usize,
		previous_offset: &mut usize,

		ptr: NonNull<u8>,
		layout: Layout,
	) {
		let _previous_offset = previous_offset;
		let _layout = layout;

		let ptr = ptr.as_ptr();

		let start = buffer.cast::<u8>().as_ptr();
		let end = unsafe { start.add(buffer.len()) };
		debug_assert!(start <= ptr && ptr < end, "Out of bounds memory address");

		let cursor = unsafe { start.add(*offset) };
		match G::DIRECTION {
			GrowDirection::Forward => {
				debug_assert!(ptr < cursor, "Double free detected");

				let header = unsafe { ptr.sub(SmallHeader::SIZE).cast::<SmallHeader>().read_unaligned() };
				let old_offset = unsafe { ptr.sub(header.align_shift()) } as usize - start as usize;

				*offset = old_offset;
			},
			GrowDirection::Backward => {
				todo!();
			},
		}
	}

	// ============================================================================
	// Comprehensive tests using shared harness
	// ============================================================================

	use crate::allocator::testing;

	/// Test Stack allocator basic operations with shared harness.
	#[test]
	fn test_stack_basic_with_harness() {
		let alloc = Stack::<Global>::new(32 * 1024).unwrap();
		testing::test_allocator_basic(&alloc);
	}

	/// Test Stack allocator alignment with shared harness.
	#[test]
	fn test_stack_alignment_with_harness() {
		let alloc = Stack::<Global>::new(64 * 1024).unwrap();
		testing::test_allocator_alignment(&alloc);
	}

	/// Test Stack allocator zeroed allocation.
	#[test]
	fn test_stack_zeroed_with_harness() {
		let alloc = Stack::<Global>::new(16 * 1024).unwrap();
		testing::test_allocator_zeroed(&alloc);
	}

	/// Test Stack allocator multiple concurrent allocations.
	#[test]
	fn test_stack_multiple_with_harness() {
		let alloc = Stack::<Global>::new(16 * 1024).unwrap();
		testing::test_allocator_multiple(&alloc);
	}

	/// Test Stack allocator stress test.
	#[test]
	fn test_stack_stress_with_harness() {
		let alloc = Stack::<Global>::new(64 * 1024).unwrap();
		testing::test_allocator_stress(&alloc, 100);
	}

	// ============================================================================
	// Stack-specific tests
	// ============================================================================

	/// Test stack allocator LIFO deallocation order.
	#[test]
	fn test_stack_lifo_deallocation() {
		let alloc = Stack::<Global>::new(4096).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Allocate three blocks
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();
		let ptr3 = alloc.allocate(layout).unwrap();

		// Stack requires LIFO deallocation - deallocate in reverse order
		unsafe {
			alloc.deallocate(ptr3.cast(), layout);
			alloc.deallocate(ptr2.cast(), layout);
			alloc.deallocate(ptr1.cast(), layout);
		}

		// After all deallocations, should be able to allocate again
		let ptr_new = alloc.allocate(layout).unwrap();
		unsafe { alloc.deallocate(ptr_new.cast(), layout) };
	}

	/// Test stack allocator capacity and usage tracking.
	#[test]
	fn test_stack_capacity_and_usage() {
		let capacity = 4096;
		let alloc = Stack::<Global>::new(capacity).unwrap();

		assert_eq!(alloc.capacity(), capacity);

		let initial_remaining = alloc.remaining();
		assert!(initial_remaining > 0);

		let layout = Layout::from_size_align(256, 8).unwrap();
		let ptr = alloc.allocate(layout).unwrap();

		assert!(
			alloc.remaining() < initial_remaining,
			"Remaining should decrease after allocation"
		);

		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}

	/// Test stack allocator exhaustion.
	#[test]
	fn test_stack_exhaustion() {
		let alloc = Stack::<Global>::new(512).unwrap();

		let layout = Layout::from_size_align(128, 8).unwrap();

		// Allocate until exhausted
		let mut ptrs = crate::vec::Vec::new();
		while let Ok(ptr) = alloc.allocate(layout) {
			ptrs.push(ptr);
			if ptrs.len() > 10 {
				break; // Safety limit
			}
		}

		// Should have allocated at least once
		assert!(!ptrs.is_empty(), "Should have allocated at least one block");

		// Next allocation should fail
		assert!(alloc.allocate(layout).is_err(), "Should fail when exhausted");

		// Deallocate in reverse order
		for ptr in ptrs.into_iter().rev() {
			unsafe { alloc.deallocate(ptr.cast(), layout) };
		}
	}

	/// Test stack allocator with various alignments.
	#[test]
	fn test_stack_various_alignments() {
		let alloc = Stack::<Global>::new(8192).unwrap();

		fn is_aligned(ptr: *const u8, align: usize) -> bool { ptr.addr() & (align - 1) == 0 }

		let alignments = [1, 2, 4, 8, 16, 32, 64];
		let mut ptrs = crate::vec::Vec::new();

		for &align in &alignments {
			let layout = Layout::from_size_align(32, align).unwrap();
			let ptr = alloc.allocate(layout).unwrap();
			assert!(
				is_aligned(ptr.as_ptr().cast::<u8>(), align),
				"Pointer not aligned to {}",
				align
			);
			ptrs.push((ptr, layout));
		}

		// Deallocate in reverse order
		for (ptr, layout) in ptrs.into_iter().rev() {
			unsafe { alloc.deallocate(ptr.cast(), layout) };
		}
	}

	/// Test stack allocator data preservation.
	#[test]
	fn test_stack_data_preservation() {
		let alloc = Stack::<Global>::new(4096).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Allocate and write data
		let ptr1 = alloc.allocate(layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr1.cast::<u8>().add(i).write(i as u8);
			}
		}

		// Allocate another block
		let ptr2 = alloc.allocate(layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr2.cast::<u8>().add(i).write((i + 100) as u8);
			}
		}

		// Verify first block data is preserved
		unsafe {
			for i in 0..64 {
				assert_eq!(ptr1.cast::<u8>().add(i).read(), i as u8);
			}
		}

		// Verify second block data
		unsafe {
			for i in 0..64 {
				assert_eq!(ptr2.cast::<u8>().add(i).read(), (i + 100) as u8);
			}
		}

		// Cleanup
		unsafe {
			alloc.deallocate(ptr2.cast(), layout);
			alloc.deallocate(ptr1.cast(), layout);
		}
	}

	/// Test stack allocator with grow forward direction.
	#[test]
	fn test_stack_grow_forward() {
		let alloc = Stack::<Global, policies::GrowForward>::new(4096).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();

		// In grow-forward mode, ptr2 should be at higher address than ptr1
		assert!(
			ptr2.as_ptr().cast::<u8>() as usize > ptr1.as_ptr().cast::<u8>() as usize,
			"Second allocation should be at higher address in grow-forward mode"
		);

		unsafe {
			alloc.deallocate(ptr2.cast(), layout);
			alloc.deallocate(ptr1.cast(), layout);
		}
	}

	/// Test stack allocator with grow backward direction.
	#[test]
	fn test_stack_grow_backward() {
		let alloc = Stack::<Global, policies::GrowBackward>::new(4096).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();

		// In grow-backward mode, ptr2 should be at lower address than ptr1
		assert!(
			(ptr2.as_ptr().cast::<u8>() as usize) < (ptr1.as_ptr().cast::<u8>() as usize),
			"Second allocation should be at lower address in grow-backward mode"
		);

		unsafe {
			alloc.deallocate(ptr2.cast(), layout);
			alloc.deallocate(ptr1.cast(), layout);
		}
	}

	/// Test SmallStack allocator basic operations.
	#[test]
	fn test_small_stack_basic() {
		let alloc = SmallStack::<DefaultStrategy, Global, GrowForward>::new(4096).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = Allocator::allocate(&alloc, layout).unwrap();

		// Write pattern
		unsafe {
			ptr.cast::<u8>().write_bytes(0xAB, 64);
		}

		unsafe { Allocator::deallocate(&alloc, ptr.cast(), layout) };
	}

	/// Test SmallStack allocator multiple allocations.
	#[test]
	fn test_small_stack_multiple() {
		let alloc = SmallStack::<DefaultStrategy, Global, GrowForward>::new(8192).unwrap();

		let layout = Layout::from_size_align(32, 8).unwrap();
		let mut ptrs = crate::vec::Vec::new();

		for i in 0..10 {
			let ptr = Allocator::allocate(&alloc, layout).unwrap();
			unsafe { ptr.cast::<u8>().write_bytes(i as u8, 32) };
			ptrs.push(ptr);
		}

		// Deallocate in reverse order
		for ptr in ptrs.into_iter().rev() {
			unsafe { Allocator::deallocate(&alloc, ptr.cast(), layout) };
		}
	}

	/// Test stack allocator stress with rapid allocate/deallocate.
	#[test]
	fn test_stack_stress_rapid() {
		let alloc = Stack::<Global>::new(32 * 1024).unwrap();
		let layout = Layout::from_size_align(32, 8).unwrap();

		for i in 0..500 {
			let ptr = alloc.allocate(layout).expect(&format!("Stress test failed at iteration {i}"));

			// Write pattern
			unsafe { ptr.cast::<u8>().write_bytes((i & 0xFF) as u8, 32) };

			// Immediately deallocate
			unsafe { alloc.deallocate(ptr.cast(), layout) };
		}
	}

	/// Test stack allocator with typed allocations.
	#[test]
	fn test_stack_typed_allocation() {
		let alloc = Stack::<Global>::new(4096).unwrap();

		#[repr(C)]
		struct TestStruct {
			a: u64,
			b: u32,
			c: [u8; 16],
		}

		let layout = Layout::new::<TestStruct>();
		let ptr = alloc.allocate(layout).unwrap();

		unsafe {
			let test_ptr = ptr.as_ptr().cast::<TestStruct>() as *mut TestStruct;
			(*test_ptr).a = 0xDEADBEEF_CAFEBABE;
			(*test_ptr).b = 0x12345678;
			(*test_ptr).c = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

			assert_eq!((*test_ptr).a, 0xDEADBEEF_CAFEBABE);
			assert_eq!((*test_ptr).b, 0x12345678);
			assert_eq!((*test_ptr).c, [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]);
		}

		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}

	/// Test stack allocator initial state.
	#[test]
	fn test_stack_initial_state() {
		let capacity = 4096;
		let alloc = Stack::<Global>::new(capacity).unwrap();

		assert_eq!(alloc.capacity(), capacity);
		// Initial remaining should be close to capacity (minus any internal overhead)
		assert!(alloc.remaining() > 0);
		assert!(alloc.remaining() <= capacity);
	}

	/// Test stack allocator with zero-size allocations.
	#[test]
	fn test_stack_zero_size_allocation() {
		let alloc = Stack::<Global>::new(4096).unwrap();

		// Zero-size allocation with valid alignment
		let layout = Layout::from_size_align(0, 8).unwrap();
		// Zero-size allocations may or may not be supported depending on implementation
		// Just verify it doesn't crash
		let _ = alloc.allocate(layout);
	}
}
