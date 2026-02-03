use saga_core::{
	alloc::Layout,
	cell::{Cell, UnsafeCell},
	hash::Hash,
	marker::{PhantomData, PhantomPinned},
	mem::{ManuallyDrop, MaybeUninit, size_of},
	num::NonZero,
	ops::{Deref, DerefMut},
	ptr::NonNull,
	slice,
};

use saga_core::{
	log::{debug, info, trace},
	mem::Alignment,
	num::NonMax,
	pin::UnsafePinned,
	ptr::non_null::SliceExt,
};
use saga_sync::atomic::Ordering;

use crate::{
	AllocError,
	Allocator,
	Global,
	Resettable,
	Usage,
	allocator::{
		DEBUG_INIT,
		GrowDirection,
		Managed,
		Markable,
		Owning,
		ResetHint,
		Unsupported,
		error,
		policies::{GrowBackward, GrowForward, GrowthDirection},
		util,
	},
	util::initial_offset,
};

// Allocators to build:
// - [X] FixedBufferAllocator - Dlang: Region(ParentAllocator, uint minAlign = platformAlignment, Flag!"growDownwards" growDownwards = No.growDownwards)
// - [X] SharedFixedBufferAllocator - Dlang: SharedRegion(ParentAllocator, uint minAlign = platformAlignment, Flag!"growDownwards" growDownwards = No.growDownwards)
// - [X] BorrowedBufferAllocator - Dlang: BorrowedRegion(uint minAlign = platformAlignment, Flag!"growDownwards" growDownwards = No.growDownwards)
// - [X] SharedBorrowedBufferAllocator - Dlang: SharedBorrowedRegion(uint minAlign = platformAlignment, Flag!"growDownwards" growDownwards = No.growDownwards)
// - [X] FixedSizeAllocator - Dlang: InSituRegion(size_t size, size_t minAlign = platformAlignment)
// - [X] FixedAllocator - Dlang: InSituRegion but with a type parameter

macro_rules! delegate_allocator {
	($field:ident) => {
		#[inline]
		fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			Allocator::allocate(&self.$field, layout)
		}

		#[inline]
		fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			self.$field.allocate_zeroed(layout)
		}

		#[inline]
		unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.$field.deallocate(ptr, layout) } }

		#[inline]
		unsafe fn reallocate(
			&self,
			ptr: NonNull<u8>,
			old_layout: Layout,
			new_layout: Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			unsafe { self.$field.reallocate(ptr, old_layout, new_layout) }
		}

		#[inline]
		unsafe fn reallocate_zeroed(
			&self,
			ptr: NonNull<u8>,
			old_layout: Layout,
			new_layout: Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			unsafe { self.$field.reallocate_zeroed(ptr, old_layout, new_layout) }
		}

		#[inline]
		unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
			unsafe { self.$field.resize(ptr, layout, new_size) }
		}

		#[inline]
		unsafe fn resize_zeroed(
			&self,
			ptr: NonNull<u8>,
			layout: Layout,
			new_size: NonZero<usize>,
		) -> Result<(), AllocError> {
			unsafe { self.$field.resize_zeroed(ptr, layout, new_size) }
		}
	};
}

macro_rules! delegate_method {
	($method:ident, $($args:tt)*) => {
		#[inline]
		fn $method(&self, $($args)*) -> Result<NonNull<[u8]>, AllocError> {
			self.imp.$method($($args)*)
		}
	};
	(unsafe $method:ident, $($args:tt)*) => {
		#[inline]
		unsafe fn $method(&self, $($args)*) -> Result<NonNull<[u8]>, AllocError> {
			self.imp.$method($($args)*)
		}
	};
	(unsafe $method:ident, $field:ident, $($args:tt)*) => {
		#[inline]
		unsafe fn $method(&self, $($args)*) -> Result<NonNull<[u8]>, AllocError> {
			self.imp.$method($($args)*)
		}
	};
	(unsafe $method:ident, $field:ident, $($args:tt)*) => {
		#[inline]
		unsafe fn $method(&self, $($args)*) -> Result<NonNull<[u8]>, AllocError> {
			self.imp.$method($($args)*)
		}
	};
}

pub type FixedSizeAllocator<const SIZE: usize, P = policies::Local, G = GrowBackward> = FixedAllocator<u8, SIZE, P, G>;

pub type LocalFixedSizeAllocator<const SIZE: usize, G = GrowBackward> = FixedAllocator<u8, SIZE, policies::Local, G>;
pub type SharedFixedSizeAllocator<const SIZE: usize, G = GrowBackward> =
	FixedAllocator<u8, SIZE, policies::ThreadSafe, G>;

#[doc(alias = "InSituRegion")]
pub type LocalFixedAllocator<T, const SIZE: usize, G = GrowBackward> = FixedAllocator<T, SIZE, policies::Local, G>;
#[doc(alias = "SharedInSituRegion")]
pub type SharedFixedAllocator<T, const SIZE: usize, G = GrowBackward> =
	FixedAllocator<T, SIZE, policies::ThreadSafe, G>;

#[doc(alias = "Region")]
pub type LocalFixedBufferAllocator<A = Global, G = GrowForward> = FixedBufferAllocator<A, policies::Local, G>;
#[doc(alias = "SharedRegion")]
pub type SharedFixedBufferAllocator<A = Global, G = GrowForward> = FixedBufferAllocator<A, policies::ThreadSafe, G>;

#[doc(alias = "BorrowedRegion")]
pub type LocalBorrowedBufferAllocator<'a, G = GrowForward> = BorrowedBufferAllocator<'a, policies::Local, G>;
#[doc(alias = "SharedBorrowedRegion")]
pub type SharedBorrowedBufferAllocator<'a, G = GrowForward> = BorrowedBufferAllocator<'a, policies::ThreadSafe, G>;

// region: FixedAllocator

// TODO: Currently we grow the forward but we should check how the platform grows the stack and adopt that behavior.
// If a user wants to deceide how to grow the stack, they can use the `BorrowedBufferAllocator` with a custom buffer which is the similar to what we do

#[doc(alias = "InSituRegion")]
#[derive(Debug)]
pub struct FixedAllocator<T, const SIZE: usize, P: Policy<G> = policies::Local, G: GrowthDirection = GrowBackward> {
	storage: UnsafePinned<MaybeUninit<[T; SIZE]>>,
	policy: P,
	flags: StorageFlags,
	_pin_and_marker: (PhantomPinned, PhantomData<G>),
}

impl<T, const SIZE: usize, P: Policy<G>, G: GrowthDirection> Drop for FixedAllocator<T, SIZE, P, G> {
	fn drop(&mut self) {
		saga_core::log::trace!(
			target: "FixedAllocator::drop",
			"Dropping FixedAllocator of size {} and alignment {}",
			Self::LAYOUT.size(),
			Self::LAYOUT.align()
		);
	}
}

unsafe impl<const SIZE: usize, T: Send> Sync for FixedAllocator<T, SIZE, policies::ThreadSafe> {}

unsafe impl<const SIZE: usize, T: Send, P: Policy<G>, G: GrowthDirection> Send for FixedAllocator<T, SIZE, P, G> {}

impl<const SIZE: usize, T, G: GrowthDirection> FixedAllocator<T, SIZE, policies::Local, G> {
	#[must_use]
	#[inline]
	/// # Safety:
	/// - The allocator is not allowed to be moved after being created i.e it must be pinned
	pub const unsafe fn new() -> Self { Self::with_policy(policies::Local::new()) }

	#[must_use]
	#[inline]
	pub const unsafe fn new_uninit() -> Self { Self::with_policy_uninit(policies::Local::new()) }
}

impl<const SIZE: usize, T, G: GrowthDirection> FixedAllocator<T, SIZE, policies::ThreadSafe, G> {
	#[must_use]
	#[inline]
	pub const unsafe fn new() -> Self { Self::with_policy(policies::ThreadSafe::new()) }

	#[must_use]
	#[inline]
	pub const unsafe fn new_uninit() -> Self { Self::with_policy_uninit(policies::ThreadSafe::new()) }
}

impl<const SIZE: usize, T, P: Policy<G>, G: GrowthDirection> FixedAllocator<T, SIZE, P, G> {
	pub const GROW_DIRECTION: GrowDirection = G::DIRECTION;
	pub const LAYOUT: Layout = Layout::new::<[T; SIZE]>();
	pub const ELEMENT_CAPACITY: usize = SIZE;
	pub const BYTE_CAPACITY: usize = SIZE * size_of::<T>();

	pub const fn with_policy(policy: P) -> Self {
		let mut buffer = MaybeUninit::<[T; SIZE]>::uninit();
		if cfg!(debug_assertions) {
			unsafe { buffer.as_mut_ptr().cast::<T>().write_bytes(DEBUG_INIT, SIZE) };
		}

		Self {
			storage: UnsafePinned::new(buffer),
			policy,
			flags: StorageFlags::FILLED,
			_pin_and_marker: (PhantomPinned, PhantomData),
		}
	}

	pub const fn with_policy_uninit(policy: P) -> Self {
		Self {
			storage: UnsafePinned::new(MaybeUninit::uninit()),
			policy,
			flags: StorageFlags::empty(),
			_pin_and_marker: (PhantomPinned, PhantomData),
		}
	}
}

impl<const SIZE: usize, T, P: Policy<G>, G: GrowthDirection> FixedAllocator<T, SIZE, P, G> {
	pub const fn as_ptr(&self) -> *const MaybeUninit<[T; SIZE]> { self.storage.get() }

	pub const fn capacity(&self) -> usize { Self::ELEMENT_CAPACITY }

	pub const fn byte_capacity(&self) -> usize { Self::BYTE_CAPACITY }

	pub const fn policy(&self) -> &P { &self.policy }

	pub const fn storage(&self) -> Storage<'_> {
		match self.flags {
			StorageFlags::ZEROED => unsafe {
				Storage::from_ptr_zeroed(self.as_bytes_non_null().cast(), Self::BYTE_CAPACITY)
			},
			_ => unsafe { Storage::from_ptr(self.as_bytes_non_null().cast(), Self::BYTE_CAPACITY) },
		}
	}

	pub fn owns_ptr(&self, ptr: NonNull<u8>) -> bool { unsafe { self.as_bytes_non_null() }.contains(ptr) }

	pub fn owns_slice_ptr(&self, slice: NonNull<[u8]>) -> bool {
		unsafe { self.as_bytes_non_null() }.contains_slice(slice)
	}

	/// # Safety:
	/// The caller is not allowed to modify the underlying storage
	#[inline(always)]
	const unsafe fn as_bytes_non_null(&self) -> NonNull<[u8]> {
		NonNull::slice_from_raw_parts(
			unsafe { NonNull::new_unchecked(self.storage.get().cast::<u8>()) },
			Self::BYTE_CAPACITY,
		)
	}

	#[inline(always)]
	const fn as_allocator(&self) -> sealed::Impl<'_, P, G> { sealed::Impl::new(self.storage(), &self.policy) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { Policy::deallocate(self.as_allocator(), ptr, layout) }
	}
}

impl<const SIZE: usize, T, G: GrowthDirection> FixedAllocator<T, SIZE, policies::Local, G> {
	pub fn make_thread_safe(self) -> FixedAllocator<T, SIZE, policies::ThreadSafe> {
		let this = ManuallyDrop::new(self);

		FixedAllocator {
			policy: policies::ThreadSafe::with_offset(
				&this.storage(),
				<policies::Local as Policy<GrowForward>>::offset(&this.policy, &this.storage()),
			),
			flags: this.flags,
			storage: UnsafePinned::new(unsafe { core::ptr::read(this.storage.get()) }),
			_pin_and_marker: (PhantomPinned, PhantomData),
		}
	}

	pub fn make_thread_safe_in_place(&mut self) -> &mut FixedAllocator<T, SIZE, policies::ThreadSafe> {
		const {
			assert!(
				Layout::new::<FixedAllocator<T, SIZE, policies::ThreadSafe>>().size()
					== Layout::new::<FixedAllocator<T, SIZE, policies::Local>>().size()
			);
			assert!(
				Layout::new::<FixedAllocator<T, SIZE, policies::ThreadSafe>>().align()
					== Layout::new::<FixedAllocator<T, SIZE, policies::Local>>().align()
			);
		}

		unsafe { core::mem::transmute(self) }
	}
}

impl<const SIZE: usize, T, P: Policy<G> + Default, G: GrowthDirection> Default for FixedAllocator<T, SIZE, P, G> {
	fn default() -> Self { Self::with_policy(P::default()) }
}

impl<const SIZE: usize, T, P: Policy<G> + PartialEq, G: GrowthDirection> PartialEq for FixedAllocator<T, SIZE, P, G> {
	fn eq(&self, other: &Self) -> bool {
		(unsafe { self.as_bytes_non_null().addr() == other.as_bytes_non_null().addr() })
			&& self.policy == other.policy
			&& self.flags == other.flags
	}
}

impl<const SIZE: usize, T, P: Policy<G> + Eq, G: GrowthDirection> Eq for FixedAllocator<T, SIZE, P, G> {}

impl<const SIZE: usize, T, P: Policy<G> + Hash, G: GrowthDirection> Hash for FixedAllocator<T, SIZE, P, G> {
	fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
		state.write_usize(self.capacity());
		unsafe { self.as_bytes_non_null().cast::<u8>().as_ref() }.hash(state);
		// self.storage_as_non_null_slice().hash(state);
		self.policy.hash(state);
		self.flags.hash(state);
	}
}

unsafe impl<const SIZE: usize, T, P: Policy<G>, G: GrowthDirection> Allocator for FixedAllocator<T, SIZE, P, G> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let res = Policy::allocate(self.as_allocator(), layout);
		let Err(_) = res else { return res };
		// Slow path
		let None = NonMax::<usize>::new(self.policy.remaining(&self.storage())) else {
			trace!(target: "FixedAllocator::allocate", "Slow path allocation failed: No more room");
			// No more room
			return Err(AllocError);
		};

		trace!(target: "FixedAllocator::allocate", "Slow path allocation invoked with storage: {:?} and byte_capacity: {}", self.storage(), Self::BYTE_CAPACITY);
		// Lazy init
		unsafe { self.policy.set_offset(0, &self.storage()) };
		debug!(
			target: "FixedAllocator::allocate",
			"Initialized FixedAllocator with remaining capacity: {} bytes",
			self.policy.remaining(&self.storage())
		);
		Policy::allocate(self.as_allocator(), layout)
	}

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let ptr = Allocator::allocate(self, layout)?;

		// Zero the memory unless we know it's already zeroed
		if !self.flags.contains(StorageFlags::ZEROED) {
			unsafe { ptr.cast::<u8>().write_bytes(0, layout.size()) };
		}

		Ok(ptr)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		if self.policy.remaining(&self.storage()) == self.storage().capacity() {
			return;
		}

		unsafe { FixedAllocator::<T, SIZE, P, G>::deallocate(self, ptr, layout) }
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		if self.policy.remaining(&self.storage()) == 0 {
			return Err(error::oom());
		}

		unsafe { Policy::resize::<false>(self.as_allocator(), ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		if self.policy.remaining(&self.storage()) == 0 {
			return Err(error::oom());
		}

		unsafe { Policy::resize::<true>(self.as_allocator(), ptr, layout, new_size) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { saga_core::alloc::reallocate::<false>(self, ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { saga_core::alloc::reallocate::<true>(self, ptr, old_layout, new_layout) }
	}
}

unsafe impl<const SIZE: usize, T, P: Policy<G>, G: GrowthDirection> Managed for FixedAllocator<T, SIZE, P, G> {}

impl<const SIZE: usize, T, P: Policy<G>, G: GrowthDirection> Markable for FixedAllocator<T, SIZE, P, G> {
	type Marker = usize;

	#[inline]
	fn create_marker(&self) -> Self::Marker { self.policy.offset(&self.storage()) }

	#[inline]
	unsafe fn reset_to_marker(&self, marker: Self::Marker) {
		unsafe { self.policy.set_offset(marker, &self.storage()) };
	}
}

impl<T, const SIZE: usize, P: Policy<G>, G: GrowthDirection> Owning for FixedAllocator<T, SIZE, P, G> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		self.owns_slice_ptr(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}
}

impl<T, const SIZE: usize, P: Policy<G>, G: GrowthDirection> Usage for FixedAllocator<T, SIZE, P, G> {
	#[inline]
	fn capacity(&self) -> usize { Self::BYTE_CAPACITY }

	#[inline]
	fn used(&self) -> usize { self.policy.offset(&self.storage()) }

	#[inline]
	fn remaining(&self) -> usize {
		// For both forward and backward growth, remaining = capacity - used
		// used() already correctly tracks bytes consumed regardless of direction
		self.capacity() - self.used()
	}
}

impl<T, const SIZE: usize, P: Policy<G>, G: GrowthDirection> Resettable for FixedAllocator<T, SIZE, P, G> {
	fn reset(&mut self, hint: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		// TODO: Avoid interior mutability here
		unsafe { self.reset_unchecked(hint) }
	}

	unsafe fn reset_unchecked(&self, hint: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		match hint {
			ResetHint::Release | ResetHint::RetainCapacity => {
				unsafe { self.policy.set_offset(0, &self.storage()) };
			},
			ResetHint::RetainWithCapacity(cap) => {
				let cap = cap.get().min(self.capacity());
				unsafe { self.policy.set_offset(self.capacity() - cap, &self.storage()) };
			},
		}

		Ok(())
	}
}

// endregion: FixedAllocator

// region: FixedBufferAllocator

#[doc(alias = "Region")]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FixedBufferAllocator<
	A: Allocator = Global,
	P: Policy<G> = policies::Local,
	G: GrowthDirection = GrowForward,
	const ALIGNMENT: usize = { size_of::<usize>() },
> {
	imp: BorrowedBufferAllocator<'static, P, G>,
	parent: A,
}

static_assertions::assert_impl_all!(FixedBufferAllocator: Send);
static_assertions::assert_not_impl_all!(FixedBufferAllocator: Sync);
static_assertions::assert_impl_all!(FixedBufferAllocator<Global, policies::ThreadSafe>: Send, Sync);

impl<A: Allocator, G: GrowthDirection, P: Policy<G>, const ALIGNMENT: usize> FixedBufferAllocator<A, P, G, ALIGNMENT> {
	pub const ALIGNMENT: Alignment = match Alignment::new(ALIGNMENT) {
		Some(alignment) => alignment,
		None => panic!("Alignment must be a power of two and greater than zero"),
	};

	pub const GROW_DIRECTION: GrowDirection = G::DIRECTION;

	#[inline]
	pub fn new(size: usize) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::new_in(size, A::default())
	}

	pub fn zeroed(size: usize) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::zeroed_in(size, A::default())
	}

	#[inline]
	pub fn with_policy(size: usize, policy: P) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::with_policy_in(size, policy, A::default())
	}

	pub fn zeroed_with_policy(size: usize, policy: P) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::zeroed_with_policy_in(size, policy, A::default())
	}

	#[inline]
	pub fn new_in(size: usize, parent: A) -> Result<Self, AllocError> {
		Ok(Self {
			imp: BorrowedBufferAllocator::new(allocate_storage(size, Self::ALIGNMENT, &parent, false)?),
			parent,
		})
	}

	#[inline]
	pub fn zeroed_in(size: usize, parent: A) -> Result<Self, AllocError> {
		Ok(Self {
			imp: BorrowedBufferAllocator::new(allocate_storage(size, Self::ALIGNMENT, &parent, true)?),
			parent,
		})
	}

	#[inline]
	pub fn with_policy_in(size: usize, policy: P, parent: A) -> Result<Self, AllocError> {
		info!(
			target: "FixedBufferAllocator::with_policy_in",
			"Allocated buffer of size {} with alignment {}",
			size,
			Self::ALIGNMENT.as_usize()
		);

		Ok(Self {
			imp: BorrowedBufferAllocator::with_policy(allocate_storage(size, Self::ALIGNMENT, &parent, false)?, policy),
			parent,
		})
	}

	#[inline]
	pub fn zeroed_with_policy_in(size: usize, policy: P, parent: A) -> Result<Self, AllocError> {
		info!(
			target: "FixedBufferAllocator::zeroed_with_policy_in",
			"Allocated zeroed buffer of size {} with alignment {}",
			size,
			Self::ALIGNMENT.as_usize()
		);

		Ok(Self {
			imp: BorrowedBufferAllocator::with_policy(allocate_storage(size, Self::ALIGNMENT, &parent, true)?, policy),
			parent,
		})
	}

	#[inline]
	pub fn from_buffer_in(buffer: NonNull<[u8]>, parent: A) -> Self {
		Self {
			imp: BorrowedBufferAllocator::new(Storage::from_slice_ptr(buffer)),
			parent,
		}
	}

	#[inline]
	pub const fn from_buffer_with_policy_in(buffer: NonNull<[u8]>, policy: P, parent: A) -> Self {
		Self {
			imp: BorrowedBufferAllocator::with_policy(Storage::from_slice_ptr(buffer), policy),
			parent,
		}
	}

	#[inline]
	pub const unsafe fn uninit_in(policy: P, parent: A) -> Self {
		Self {
			imp: BorrowedBufferAllocator::with_policy(Storage::uninit(), policy),
			parent,
		}
	}
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> FixedBufferAllocator<A, P, G> {
	#[inline]
	pub const fn capacity(&self) -> usize { self.imp.capacity() }

	#[inline]
	pub const fn as_ptr(&self) -> *const u8 { self.imp.as_ptr() }

	#[inline]
	pub const fn as_mut_ptr(&mut self) -> *mut u8 { self.imp.as_mut_ptr() }

	#[inline]
	pub const fn as_non_null(&self) -> NonNull<u8> { self.imp.as_non_null() }

	#[inline]
	pub const fn storage(&self) -> &Storage<'static> { &self.imp.storage }
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>, const ALIGNMENT: usize> Drop
	for FixedBufferAllocator<A, P, G, ALIGNMENT>
{
	fn drop(&mut self) {
		info!(
			target: "FixedBufferAllocator::drop",
			"Deallocating FixedBufferAllocator with size {} and alignment {}",
			self.imp.storage.capacity(),
			Alignment::MIN.as_usize()
		);

		// SAFETY: we are the only ones using this allocator, so we can safely deallocate it
		unsafe {
			self.parent.deallocate(
				self.imp.storage.as_non_null(),
				Layout::from_size_align_unchecked(self.imp.storage.capacity(), ALIGNMENT),
			)
		};
	}
}

unsafe impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Allocator for FixedBufferAllocator<A, P, G> {
	//? NOTE: Maybe add support for resizing (not reallocation) the stack allocation if it runs out of memory
	delegate_allocator!(imp);
}

unsafe impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Managed for FixedBufferAllocator<A, P, G> {}

impl<A: Allocator, G: GrowthDirection> Resettable for FixedBufferAllocator<A, policies::Local, G> {
	#[inline]
	fn reset(&mut self, mode: ResetHint) -> Result<(), Unsupported> { self.imp.reset(mode) }

	#[inline]
	unsafe fn reset_unchecked(&self, mode: ResetHint) -> Result<(), Unsupported> {
		unsafe { self.imp.reset_unchecked(mode) }
	}
}

impl<A: Allocator, G: GrowthDirection> Resettable for FixedBufferAllocator<A, policies::ThreadSafe, G> {
	#[inline]
	fn reset(&mut self, mode: ResetHint) -> Result<(), Unsupported> { self.imp.reset(mode) }

	#[inline]
	unsafe fn reset_unchecked(&self, mode: ResetHint) -> Result<(), Unsupported> {
		unsafe { self.imp.reset_unchecked(mode) }
	}
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Owning for FixedBufferAllocator<A, P, G> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		self.imp
			.owns_slice_ptr(NonNull::slice_from_raw_parts(ptr.cast(), layout.size()))
	}
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Usage for FixedBufferAllocator<A, P, G> {
	#[inline]
	fn capacity(&self) -> usize { self.imp.capacity() }

	#[inline]
	fn used(&self) -> usize { self.imp.offset() }

	#[inline]
	fn remaining(&self) -> usize {
		// For both forward and backward growth, remaining = capacity - used
		// used() already correctly tracks bytes consumed regardless of direction
		self.capacity() - self.used()
	}
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Markable for FixedBufferAllocator<A, P, G> {
	type Marker = usize;

	#[inline]
	fn create_marker(&self) -> Self::Marker { self.imp.offset() }

	#[inline]
	unsafe fn reset_to_marker(&self, marker: Self::Marker) { unsafe { self.imp.set_offset(marker) }; }
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> Deref for FixedBufferAllocator<A, P, G> {
	type Target = BorrowedBufferAllocator<'static, P, G>;

	fn deref(&self) -> &Self::Target { &self.imp }
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> DerefMut for FixedBufferAllocator<A, P, G> {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.imp }
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> AsRef<BorrowedBufferAllocator<'static, P, G>>
	for FixedBufferAllocator<A, P, G>
{
	#[inline]
	fn as_ref(&self) -> &BorrowedBufferAllocator<'static, P, G> { &self.imp }
}

impl<A: Allocator, G: GrowthDirection, P: Policy<G>> AsMut<BorrowedBufferAllocator<'static, P, G>>
	for FixedBufferAllocator<A, P, G>
{
	#[inline]
	fn as_mut(&mut self) -> &mut BorrowedBufferAllocator<'static, P, G> { &mut self.imp }
}

#[inline]
fn allocate_storage(
	size: usize,
	alignment: Alignment,
	parent: &impl Allocator,
	zeroed: bool,
) -> Result<Storage<'static>, AllocError> {
	let layout = unsafe { Layout::from_size_align_unchecked(size, alignment.as_usize()) };
	let buffer = if zeroed { parent.allocate_zeroed(layout) } else { parent.allocate(layout) }?;
	Ok(if zeroed { Storage::from_slice_ptr_zeroed(buffer) } else { Storage::from_slice_ptr(buffer) })
}

// endregion: FixedBufferAllocator

// region: BorrowedBufferAllocator

#[doc(alias = "BorrowedRegion")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BorrowedBufferAllocator<'a, P: Policy<G> = policies::Local, G: GrowthDirection = GrowForward> {
	storage: Storage<'a>,
	// min_alignment: Alignment,
	policy: P,
	_marker: PhantomData<G>,
}

static_assertions::assert_impl_all!(BorrowedBufferAllocator<'_,  policies::Local, GrowForward>: Send);
static_assertions::assert_impl_all!(BorrowedBufferAllocator<'_,  policies::Local, GrowBackward>: Send);
static_assertions::assert_not_impl_all!(BorrowedBufferAllocator<'_,policies::Local, GrowForward>: Sync);
static_assertions::assert_not_impl_all!(BorrowedBufferAllocator<'_,policies::Local, GrowBackward>: Sync);
static_assertions::assert_impl_all!(BorrowedBufferAllocator<'_, policies::ThreadSafe, GrowForward>: Send, Sync);
static_assertions::assert_impl_all!(BorrowedBufferAllocator<'_, policies::ThreadSafe, GrowBackward>: Send, Sync);

unsafe impl<G: GrowthDirection> Send for BorrowedBufferAllocator<'_, policies::Local, G> {}

unsafe impl<G: GrowthDirection> Send for BorrowedBufferAllocator<'_, policies::ThreadSafe, G> {}
unsafe impl<G: GrowthDirection> Sync for BorrowedBufferAllocator<'_, policies::ThreadSafe, G> {}

impl<'a, G: GrowthDirection, P: Policy<G>> BorrowedBufferAllocator<'a, P, G> {
	pub const GROW_DIRECTION: GrowDirection = G::DIRECTION;

	#[must_use]
	#[inline]
	pub fn new(storage: Storage<'a>) -> Self {
		Self {
			storage,
			// min_alignment: Alignment::MIN,
			policy: Policy::new(&storage),
			_marker: PhantomData,
		}
	}

	#[must_use]
	#[inline]
	pub const fn with_policy(storage: Storage<'a>, policy: P) -> Self {
		Self {
			storage,
			// min_alignment: Alignment::MIN,
			policy,
			_marker: PhantomData,
		}
	}
}

impl<'a, G: GrowthDirection, P: Policy<G>> BorrowedBufferAllocator<'a, P, G> {
	#[inline]
	pub const fn policy(&self) -> &P { &self.policy }

	#[inline]
	pub const fn capacity(&self) -> usize { self.storage.capacity() }

	#[inline]
	pub fn offset(&self) -> usize { self.policy.offset(&self.storage) }

	pub unsafe fn set_offset(&self, offset: usize) {
		debug_assert!(offset <= self.storage.capacity());
		unsafe { self.policy.set_offset(offset, &self.storage) };
	}

	#[inline]
	pub const fn as_ptr(&self) -> *const u8 { self.storage.as_ptr() }

	#[inline]
	pub const fn as_mut_ptr(&mut self) -> *mut u8 { self.storage.as_ptr() }

	#[inline]
	pub const fn as_non_null(&self) -> NonNull<u8> { self.storage.as_non_null() }

	#[inline]
	pub fn owns_ptr(&self, ptr: NonNull<u8>) -> bool { self.storage.as_non_null_slice().contains(ptr) }

	#[inline]
	pub fn owns_slice_ptr(&self, slice: NonNull<[u8]>) -> bool {
		self.storage.as_non_null_slice().contains_slice(slice)
	}

	#[inline(always)]
	const fn as_allocator(&self) -> sealed::Impl<'_, P, G> { sealed::Impl::new(self.storage, &self.policy) }

	// fn aligned_start(&self) -> NonNull<u8> { saga_core::mem::align_up(self.storage.start(), self.min_alignment) }

	// fn aligned_end(&self) -> NonNull<u8> { saga_core::mem::align_up(self.storage.end(), self.min_alignment) }
}

impl<'a, G: GrowthDirection> BorrowedBufferAllocator<'a, policies::Local, G> {
	#[inline]
	pub const fn len(&self) -> usize {
		// self.policy.offset.get()
		self.capacity() - self.policy.remaining.get()
	}

	#[inline]
	pub const fn is_empty(&self) -> bool { self.len() == 0 }

	#[inline]
	pub const fn available(&self) -> usize {
		// self.capacity() - self.policy.offset.get()
		self.policy.remaining.get()
	}

	pub unsafe fn set_remaining(&self, remaining: usize) {
		debug_assert!(remaining <= self.storage.capacity());
		unsafe { self.policy.set_remaining(remaining) };
	}
}

impl<'a, G: GrowthDirection> BorrowedBufferAllocator<'a, policies::ThreadSafe, G> {
	#[inline]
	pub fn len(&self) -> usize {
		// self.policy.offset.load(Ordering::Relaxed)
		self.storage.capacity() - self.policy.remaining.load(Ordering::Relaxed)
	}

	#[inline]
	pub fn is_empty(&self) -> bool { self.len() == 0 }

	#[inline]
	pub fn available(&self) -> usize { self.policy.remaining.load(Ordering::Relaxed) }
}

unsafe impl<'a, G: GrowthDirection, P: Policy<G>> Allocator for BorrowedBufferAllocator<'a, P, G> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		Policy::allocate(self.as_allocator(), layout)
	}

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let ptr = Policy::allocate(self.as_allocator(), layout)?;

		if !self.storage.flags().contains(StorageFlags::ZEROED) {
			unsafe { ptr.cast::<u8>().write_bytes(0, layout.size()) };
		}

		Ok(ptr)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { Policy::deallocate(self.as_allocator(), ptr, layout) }
	}

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { Policy::resize::<false>(self.as_allocator(), ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { Policy::resize::<true>(self.as_allocator(), ptr, layout, new_size) }
	}
}

unsafe impl<'a, G: GrowthDirection, P: Policy<G>> Managed for BorrowedBufferAllocator<'a, P, G> {}

impl<G: GrowthDirection> Resettable for BorrowedBufferAllocator<'_, policies::Local, G> {
	fn reset(&mut self, hint: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		*self.policy.remaining.get_mut() = self.storage.capacity();
		Ok(())
	}

	#[inline]
	unsafe fn reset_unchecked(&self, _mode: ResetHint) -> Result<(), Unsupported> {
		self.policy.remaining.set(self.storage.capacity());
		Ok(())
	}
}

impl<G: GrowthDirection> Resettable for BorrowedBufferAllocator<'_, policies::ThreadSafe, G> {
	#[inline]
	fn reset(&mut self, _mode: ResetHint) -> Result<(), Unsupported> {
		*self.policy.remaining.get_mut() = self.storage.capacity();
		Ok(())
	}

	unsafe fn reset_unchecked(&self, _mode: ResetHint) -> Result<(), Unsupported> {
		self.policy.remaining.store(self.storage.capacity(), Ordering::Release);
		Ok(())
	}
}

impl<G: GrowthDirection, P: Policy<G>> Owning for BorrowedBufferAllocator<'_, P, G> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		self.storage
			.as_non_null_slice()
			.contains_slice(NonNull::slice_from_raw_parts(ptr.cast(), layout.size()))
	}
}

// endregion: BorrowedBufferAllocator

pub trait Policy<G: GrowthDirection = GrowBackward>: sealed::Sealed + Sized {
	#[doc(hidden)]
	const GROW_DIRECTION: GrowDirection = G::DIRECTION;

	// fn offset(&self) -> usize;

	#[doc(hidden)]
	fn new(storage: &Storage<'_>) -> Self;

	#[doc(hidden)]
	fn offset(&self, storage: &Storage<'_>) -> usize;

	#[doc(hidden)]
	fn remaining(&self, storage: &Storage<'_>) -> usize;

	#[doc(hidden)]
	unsafe fn set_offset(&self, offset: usize, storage: &Storage<'_>);

	// #[doc(hidden)]
	// fn cursor(&self) -> Option<NonNull<u8>>;

	// #[doc(hidden)]
	// unsafe fn set_cursor(&self, ptr: NonNull<u8>);

	#[doc(hidden)]
	fn allocate(allocator: sealed::Impl<'_, Self, G>, layout: Layout) -> Result<NonNull<[u8]>, AllocError>;

	#[doc(hidden)]
	unsafe fn resize<const GROW_ZEROED: bool>(
		allocator: sealed::Impl<'_, Self, G>,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		let _ = allocator;
		util::no_resize(ptr, layout, new_size)
	}

	#[doc(hidden)]
	unsafe fn deallocate(allocator: sealed::Impl<'_, Self, G>, ptr: NonNull<u8>, layout: Layout) {
		let _ = (allocator, ptr, layout);
	}
}

// region: Storage

#[derive(Debug, Clone, Copy)]
pub struct Storage<'a> {
	buffer: NonNull<[u8]>,
	// buffer: NonNull<u8>,
	// buffer_len: usize,
	flags: StorageFlags,
	_marker: PhantomData<&'a [u8]>,
}

static_assertions::assert_impl_all!(&mut [u8]: Send);
static_assertions::assert_impl_all!(&mut [MaybeUninit<u8>]: Send);
static_assertions::assert_impl_all!(Storage: Send);
static_assertions::assert_not_impl_all!(Storage: Sync);

unsafe impl Send for Storage<'_> {}

impl<'a> Storage<'a> {
	#[inline]
	pub fn new(buffer: &'a mut [u8]) -> Self {
		let this = unsafe { Self::from_ptr(NonNull::new_unchecked(buffer.as_mut_ptr().cast()), buffer.len()) };
		Self {
			flags: this.flags | StorageFlags::FILLED,
			..this
		}
	}

	#[inline]
	pub fn new_uninit(buffer: &'a mut [MaybeUninit<u8>]) -> Self {
		unsafe { Self::from_ptr(NonNull::new_unchecked(buffer.as_mut_ptr().cast()), buffer.len()) }
	}

	#[inline]
	pub const unsafe fn from_ptr(buffer: NonNull<u8>, len: usize) -> Self {
		Self {
			buffer: NonNull::slice_from_raw_parts(buffer, len),
			// buffer,
			// buffer_len: len,
			..Self::uninit()
		}
	}

	#[inline]
	pub const unsafe fn from_ptr_zeroed(buffer: NonNull<u8>, len: usize) -> Self {
		Self {
			buffer: NonNull::slice_from_raw_parts(buffer, len),
			// buffer,
			// buffer_len: len,
			flags: StorageFlags::FILLED.union(StorageFlags::ZEROED),
			..Self::uninit()
		}
	}

	#[inline]
	pub const fn from_slice_ptr(buffer: NonNull<[u8]>) -> Self {
		Self {
			buffer,
			// buffer: buffer.cast(),
			// buffer_len: buffer.len(),
			..Self::uninit()
		}
	}

	#[inline]
	pub const fn from_slice_ptr_zeroed(buffer: NonNull<[u8]>) -> Self {
		Self {
			buffer,
			flags: StorageFlags::FILLED.union(StorageFlags::ZEROED),
			..Self::uninit()
		}
	}

	#[inline]
	pub(crate) const fn uninit() -> Self {
		Self {
			buffer: NonNull::slice_from_raw_parts(NonNull::<u8>::dangling(), 0),

			// buffer: NonNull::dangling(),
			// buffer_len: 0,
			flags: StorageFlags::empty(),
			_marker: PhantomData,
		}
	}
}

impl Storage<'_> {
	#[inline]
	pub const fn capacity(&self) -> usize { self.buffer.len() }

	#[inline]
	pub const fn is_zeroed(&self) -> bool { self.flags.contains(StorageFlags::ZEROED) }

	#[inline]
	pub const fn is_filled(&self) -> bool { self.flags.contains(StorageFlags::FILLED) }

	pub fn fill(&mut self, value: u8) {
		self.as_mut_uninit_slice().fill(MaybeUninit::new(value));
		self.flags |= StorageFlags::INIT | StorageFlags::FILLED;
	}

	// #[inline]
	// pub const fn capacity(&self) -> usize { self.buffer_len }

	#[inline]
	pub(crate) const fn flags(&self) -> StorageFlags { self.flags }

	#[inline]
	pub const fn as_slice(&self) -> &[u8] {
		unsafe {
			slice::from_raw_parts(
				self.buffer.cast::<u8>().as_ptr(),
				match self.flags.contains(StorageFlags::FILLED) {
					true => self.capacity(),
					false => 0,
				},
			)
		}
	}

	#[inline]
	pub fn as_mut_slice(&mut self) -> &mut [u8] {
		unsafe {
			slice::from_raw_parts_mut(
				self.buffer.cast::<u8>().as_ptr(),
				match self.flags.contains(StorageFlags::FILLED) {
					true => self.capacity(),
					false => 0,
				},
			)
		}
	}

	#[inline]
	pub const fn as_uninit_slice(&self) -> &[MaybeUninit<u8>] {
		unsafe { slice::from_raw_parts(self.buffer.as_ptr().cast(), self.capacity()) }
	}

	#[inline]
	pub fn as_mut_uninit_slice(&mut self) -> &mut [MaybeUninit<u8>] {
		unsafe { slice::from_raw_parts_mut(self.buffer.as_ptr().cast(), self.capacity()) }
	}

	#[inline]
	pub(crate) const fn start(&self) -> NonNull<u8> { self.buffer.cast::<u8>() }

	#[inline]
	pub(crate) const fn end(&self) -> NonNull<u8> { unsafe { self.start().byte_add(self.capacity()) } }

	#[inline]
	pub(crate) const fn as_ptr(&self) -> *mut u8 { self.start().as_ptr() }

	// #[inline]
	// pub(crate) const fn as_mut_ptr(&self) -> *mut u8 { self.buffer.as_ptr().cast() }

	#[inline]
	pub(crate) const fn as_non_null(&self) -> NonNull<u8> { self.start() }

	#[inline]
	pub(crate) const fn as_non_null_slice(&self) -> NonNull<[u8]> {
		NonNull::slice_from_raw_parts(self.buffer.cast::<u8>(), self.capacity())
	}

	#[inline]
	pub(crate) const fn initial_capacity(&self, grow_direction: GrowDirection) -> usize {
		initial_offset(grow_direction, self.capacity())
	}
}

impl PartialEq for Storage<'_> {
	#[inline]
	fn eq(&self, other: &Self) -> bool { self.buffer.cast::<u8>() == other.buffer.cast::<u8>() }
}

impl Eq for Storage<'_> {}

impl Hash for Storage<'_> {
	#[inline]
	fn hash<H: core::hash::Hasher>(&self, state: &mut H) { self.as_slice().hash(state) }
}

impl AsRef<[u8]> for Storage<'_> {
	#[inline]
	fn as_ref(&self) -> &[u8] { self.as_slice() }
}

impl AsMut<[u8]> for Storage<'_> {
	#[inline]
	fn as_mut(&mut self) -> &mut [u8] { self.as_mut_slice() }
}

impl AsRef<[MaybeUninit<u8>]> for Storage<'_> {
	#[inline]
	fn as_ref(&self) -> &[MaybeUninit<u8>] { self.as_uninit_slice() }
}

impl AsMut<[MaybeUninit<u8>]> for Storage<'_> {
	#[inline]
	fn as_mut(&mut self) -> &mut [MaybeUninit<u8>] { self.as_mut_uninit_slice() }
}

impl<'a> From<&'a mut [u8]> for Storage<'a> {
	#[inline]
	fn from(buffer: &'a mut [u8]) -> Self { Self::new(buffer) }
}

impl<'a> From<&'a mut [MaybeUninit<u8>]> for Storage<'a> {
	#[inline]
	fn from(buffer: &'a mut [MaybeUninit<u8>]) -> Self { Self::new_uninit(buffer) }
}

impl From<NonNull<[u8]>> for Storage<'_> {
	#[inline]
	fn from(buffer: NonNull<[u8]>) -> Self { Self::from_slice_ptr(buffer) }
}

// endregion: Storage

bitflags::bitflags! {
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct StorageFlags: u8 {
		const INIT = 1 << 0;
		const FILLED = 1 << 1;
		const ZEROED = 1 << 2;
	}
}

pub mod policies {
	use saga_core::{
		log::{debug, warn},
		mem::{self, Alignment},
		ptr::{self, non_null::NonNullExt},
	};
	use saga_sync::atomic::{AtomicUsize, Ordering};

	use crate::{
		allocator::{ResizeOp, error},
		util::try_err,
	};

	use super::{sealed::Impl, *};

	pub(super) const NULL_OFFSET: usize = usize::MAX;

	#[derive(Debug, Default)]
	pub struct ThreadSafe {
		pub(super) remaining: AtomicUsize,
	}

	impl ThreadSafe {
		#[must_use]
		#[inline]
		pub const fn new() -> Self {
			Self {
				remaining: AtomicUsize::new(NULL_OFFSET),
			}
		}

		pub const fn with_offset(storage: &Storage, offset: usize) -> Self {
			Self {
				remaining: AtomicUsize::new(storage.capacity() - offset),
			}
		}
	}

	impl<G: GrowthDirection> Policy<G> for ThreadSafe {
		#[inline]
		fn new(storage: &Storage) -> Self {
			Self {
				remaining: AtomicUsize::new(storage.capacity()),
			}
		}

		#[inline(always)]
		fn offset(&self, storage: &Storage) -> usize { storage.capacity() - self.remaining.load(Ordering::Relaxed) }

		#[inline(always)]
		fn remaining(&self, _storage: &Storage<'_>) -> usize { self.remaining.load(Ordering::Relaxed) }

		unsafe fn set_offset(&self, offset: usize, storage: &Storage) {
			self.remaining.store(storage.capacity() - offset, Ordering::Release);
		}

		#[inline(always)]
		fn allocate(allocator: Impl<'_, Self, G>, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			// Copied from https://github.com/ziglang/zig/blob/master/lib/std/heap.zig#L481
			// TODO: check remaining space too
			if layout.size() > allocator.storage.capacity() {
				return Err(error::oom());
			}

			let mut remaining = allocator.policy.remaining.load(Ordering::Relaxed);

			match <Self as Policy<G>>::GROW_DIRECTION {
				GrowDirection::Forward => loop {
					let offset = allocator.storage.capacity() - remaining;
					let cursor = unsafe { allocator.storage.start().byte_add(offset) };
					let aligned_cursor = unsafe { cursor.byte_add(cursor.align_offset(layout.align())) };
					let new_cursor = unsafe { aligned_cursor.byte_add(layout.size()) };

					if aligned_cursor < cursor || new_cursor < aligned_cursor || new_cursor > allocator.storage.end() {
						return Err(error::oom());
					}

					match allocator.policy.remaining.compare_exchange_weak(
						remaining,
						remaining - (new_cursor.addr().get() - cursor.addr().get()),
						Ordering::AcqRel,
						Ordering::Relaxed,
					) {
						Ok(_) => break Ok(NonNull::slice_from_raw_parts(aligned_cursor, layout.size())),
						Err(cur) => remaining = cur,
					}

					// 	let cursor = unsafe { buffer.add(offset) };
					// 	let adjust_off = cursor.align_offset(layout.align());
					// 	let aligned_offset = offset + adjust_off;
					// 	let next_offset = aligned_offset + layout.size();
					// 	if next_offset > allocator.storage.capacity() {
					// 		return Err(AllocError);
					// 	}

					// 	match allocator.policy.cursor.compare_exchange_weak(
					// 		offset,
					// 		next_offset,
					// 		Ordering::AcqRel,
					// 		Ordering::Acquire,
					// 	) {
					// 		Ok(_) => {
					// 			break Ok(NonNull::slice_from_raw_parts(
					// 				unsafe { NonNull::new_unchecked(buffer.add(aligned_offset)) },
					// 				layout.size(),
					// 			))
					// 		},
					// 		Err(failed_offset) => offset = failed_offset,
					// 	}
				},
				GrowDirection::Backward => loop {
					let offset = remaining;
					let cursor = unsafe { allocator.storage.start().byte_add(offset) };
					let aligned_cursor = unsafe { cursor.byte_sub(layout.size()) };
					let new_cursor = unsafe {
						aligned_cursor
							.byte_sub(ptr::align_down_offset(aligned_cursor.as_ptr(), Alignment::from(layout)))
					};

					if aligned_cursor > cursor || new_cursor > aligned_cursor || new_cursor < allocator.storage.start()
					{
						return Err(error::oom());
					}

					match allocator.policy.remaining.compare_exchange_weak(
						remaining,
						remaining - (cursor.addr().get() - new_cursor.addr().get()),
						Ordering::AcqRel,
						Ordering::Relaxed,
					) {
						Ok(_) => break Ok(NonNull::slice_from_raw_parts(new_cursor, layout.size())),
						Err(cur) => remaining = cur,
					}
				},
			}
		}

		unsafe fn deallocate(allocator: Impl<'_, Self, G>, ptr: NonNull<u8>, layout: Layout) {
			let remaining = match <Self as Policy<G>>::GROW_DIRECTION {
				GrowDirection::Forward => allocator.storage.end().addr().get() - ptr.addr().get(),
				GrowDirection::Backward => ptr.addr().get() - allocator.storage.start().addr().get(),
			};

			if allocator
				.policy
				.remaining
				.compare_exchange(
					remaining,
					remaining + layout.size(),
					Ordering::Release,
					Ordering::Relaxed,
				)
				.is_ok() && allocator.storage.is_filled()
			{
				unsafe { ptr.cast::<u8>().write_bytes(0, layout.size()) };
			}
		}
	}

	#[derive(Debug, PartialEq, Eq)]
	pub struct Local {
		pub(super) remaining: Cell<usize>,
	}

	impl Local {
		#[must_use]
		#[inline]
		pub const fn new() -> Self {
			Self {
				remaining: Cell::new(NULL_OFFSET),
			}
		}

		pub const fn offset(&self, storage: &Storage) -> usize { storage.capacity() - self.remaining.get() }

		pub unsafe fn set_remaining(&self, remaining: usize) { self.remaining.set(remaining) }
	}

	impl Default for Local {
		fn default() -> Self { Self::new() }
	}

	impl<G: GrowthDirection> Policy<G> for Local {
		#[inline]
		fn new(storage: &Storage<'_>) -> Self {
			Self {
				remaining: Cell::new(storage.capacity()),
			}
		}

		#[inline(always)]
		fn offset(&self, storage: &Storage<'_>) -> usize { storage.capacity().saturating_sub(self.remaining.get()) }

		#[inline(always)]
		fn remaining(&self, _storage: &Storage<'_>) -> usize { self.remaining.get() }

		#[inline(always)]
		unsafe fn set_offset(&self, offset: usize, storage: &Storage<'_>) {
			self.remaining.set(storage.capacity() - offset);
		}

		#[inline(always)]
		fn allocate(allocator: Impl<'_, Self, G>, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
			let size = layout.size();

			// Copied from https://github.com/ziglang/zig/blob/master/lib/std/heap.zig#L423
			if size > allocator.available() {
				debug!("Not enough space to allocate {layout:?}");
				return Err(error::oom());
			}

			let start = allocator.storage.start();
			let end = allocator.storage.end();
			let offset = allocator.policy.offset(&allocator.storage);
			info!(
				target: "FixedBufferAllocator<Local>::allocate",
				"Offset: {}, Remaining: {}", offset, allocator.policy.remaining.get()
			);
			// let cursor = NonNull::new(allocator.policy.cursor()).ok_or_else(error::out_of_bounds)?;
			let align = Alignment::from(layout);

			// let adjust_off = cursor.align_offset(layout.align());
			// let aligned_cursor = unsafe { cursor.byte_add(adjust_off) };
			// let next_cursor = unsafe { aligned_cursor.byte_add(layout.size()) };

			// if next_cursor > allocator.storage.end() {
			// 	return Err(error::oom());
			// }

			let (aligned_cursor, offset) = match G::DIRECTION {
				GrowDirection::Forward => {
					let cursor = unsafe { start.byte_add(offset) };
					let aligned_ptr = unsafe { NonNullExt::align_up(cursor, align).unwrap_unchecked() };
					let offset = aligned_ptr.addr().get() - start.addr().get();
					let next_offset = try_err!(offset.checked_add(size), "overflow");

					match next_offset > allocator.storage.capacity() {
						true => return Err(error::oom()),
						false => (aligned_ptr, next_offset),
					}
				},
				GrowDirection::Backward => {
					let cursor = unsafe { end.byte_sub(offset) };
					debug_assert!((cursor.addr().get()).checked_sub(size).is_some(), "overflow");

					let aligned_ptr = unsafe { NonNullExt::align_down(cursor.sub(size), align).ok_or(AllocError) }?;
					// let next_offset = allocator.storage.capacity() - (end.as_ptr().addr() - aligned_ptr.addr().get());
					let next_offset = end.addr().get() - aligned_ptr.addr().get();
					(aligned_ptr, next_offset)
				},
			};

			unsafe { <Self as Policy<G>>::set_offset(allocator.policy, offset, &allocator.storage) };

			info!(
				target: "FixedBufferAllocator<Local>::allocate",
				"Next offset: {offset}, remaining: {}, aligned_cursor: {aligned_cursor:p}",
				allocator.policy.remaining.get()
			);

			Ok(NonNull::slice_from_raw_parts(aligned_cursor, layout.size()))
		}

		#[inline(always)]
		unsafe fn resize<const GROW_ZEROED: bool>(
			allocator: Impl<'_, Self, G>,
			ptr: NonNull<u8>,
			layout: Layout,
			new_size: NonZero<usize>,
		) -> Result<(), AllocError> {
			// Copied from https://github.com/ziglang/zig/blob/master/lib/std/heap.zig#L435

			let buffer = NonNull::slice_from_raw_parts(ptr.cast(), layout.size());
			debug_assert!(allocator.storage.as_non_null_slice().contains_slice(buffer));

			let offset = allocator.policy.offset(&allocator.storage);
			let cursor = unsafe { allocator.storage.start().byte_add(offset) };
			// let cursor = NonNull::new(allocator.policy.cursor()).ok_or_else(|| error::out_of_bounds())?;
			if ptr >= cursor {
				return Err(error::dangling_pointer());
			}

			let old_size = layout.size();
			let new_size = new_size.get();

			match (
				<Self as Policy<G>>::GROW_DIRECTION,
				ResizeOp::new(layout.size(), new_size),
			) {
				(GrowDirection::Backward, Some(ResizeOp::Grow)) => {
					warn!("Resizing only supported `GrowDirection::Forward` allocators for growing allocations");
					Err(AllocError)
				},
				(GrowDirection::Backward, Some(ResizeOp::Shrink) | None) => Ok(()),
				(GrowDirection::Forward, op) => {
					let ptr = ptr.cast::<u8>();

					let next_offset = match op {
						None => return Ok(()),
						Some(ResizeOp::Grow) => {
							let to_add = new_size - old_size;
							let next_offset = offset + to_add;

							if next_offset > allocator.storage.capacity() {
								return Err(error::oom());
							}

							if GROW_ZEROED && !allocator.storage.is_zeroed() {
								unsafe { ptr.add(old_size).write_bytes(0, to_add) };
							}

							next_offset
						},
						Some(ResizeOp::Shrink) => {
							let shrink_amount = old_size - new_size;
							debug_assert!(
								offset >= shrink_amount,
								"Shrink would underflow: offset={}, shrink_amount={}",
								offset,
								shrink_amount
							);
							offset.saturating_sub(shrink_amount)
						},
					};

					unsafe { <Self as Policy<G>>::set_offset(allocator.policy, next_offset, &allocator.storage) };

					Ok(())
				},
			}
		}

		#[inline(always)]
		unsafe fn deallocate(allocator: Impl<'_, Self, G>, ptr: NonNull<u8>, layout: Layout) {
			debug_assert!(allocator.storage.as_non_null_slice().contains(ptr));

			if allocator.is_last_allocation(NonNull::slice_from_raw_parts(ptr.cast(), layout.size())) {
				if allocator.storage.is_filled() {
					unsafe { ptr.cast::<u8>().write_bytes(0, layout.size()) };
				}

				let ptr = ptr.addr().get();

				unsafe {
					<Self as Policy<G>>::set_offset(
						allocator.policy,
						match <Self as Policy<G>>::GROW_DIRECTION {
							GrowDirection::Forward => ptr - allocator.storage.start().addr().get(),
							GrowDirection::Backward => allocator.storage.end().addr().get() - ptr,
						},
						&allocator.storage,
					)
				};
			}
		}
	}
}

mod sealed {
	use saga_core::{marker::PhantomData, ptr::NonNull};

	use saga_core::num::NonMax;

	use super::{
		Policy,
		policies::{self, Local, ThreadSafe},
	};
	use crate::allocator::{GrowDirection, policies::GrowthDirection, strategy::fixed::Storage};

	pub trait Sealed {}

	impl Sealed for Local {}
	impl Sealed for ThreadSafe {}

	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct Impl<'a, P: Policy<G>, G: GrowthDirection> {
		pub(super) storage: Storage<'a>,
		pub(super) policy: &'a P,
		_marker: PhantomData<G>,
	}

	impl<'a, G: GrowthDirection, P: Policy<G>> Impl<'a, P, G> {
		pub(super) const fn new(storage: Storage<'a>, policy: &'a P) -> Self {
			Self {
				storage,
				policy,
				_marker: PhantomData,
			}
		}
	}

	impl<G: GrowthDirection> Impl<'_, policies::Local, G> {
		const GROW_DIRECTION: GrowDirection = G::DIRECTION;

		/// NOTE: this will not work in all cases, if the last allocation had an adjusted offset
		///       then we won't be able to determine what the last allocation was.  This is because
		///       the alignForward operation done in alloc is not reversible.
		pub(super) fn is_last_allocation(&self, ptr: NonNull<[u8]>) -> bool {
			// let cursor = unsafe { NonNull::new_unchecked(self.policy.cursor()) };

			let offset = self.policy.offset(&self.storage);
			match Self::GROW_DIRECTION {
				GrowDirection::Forward => {
					let cursor = unsafe { self.storage.start().byte_add(offset) };
					unsafe { ptr.cast::<u8>().add(ptr.len()) == cursor }
				},
				GrowDirection::Backward => {
					let cursor = unsafe { self.storage.end().byte_sub(offset) };
					ptr.cast::<u8>() == cursor
				},
			}
		}

		pub(super) fn available(&self) -> usize {
			match NonMax::<usize>::new(self.policy.remaining.get()) {
				None => 0,
				Some(_) => <policies::Local as Policy<G>>::remaining(self.policy, &self.storage),
			}
		}
	}
}

#[cfg(test)]
mod tests {
	// use test_log::test;

	use saga_core::ptr::{NonNull, null_mut};

	use saga_core::{defer, log::debug, mem::Bytes};

	use super::{Alignment, Allocator, FixedBufferAllocator, FixedSizeAllocator, Global, Layout};
	use crate::{
		Owning,
		Resettable,
		Usage,
		allocator::{
			BorrowedBufferAllocator,
			LoggingAllocator,
			Markable,
			ResetHint,
			SharedBorrowedBufferAllocator,
			SharedFixedBufferAllocator,
			fixed::{LocalBorrowedBufferAllocator, Storage},
			fixed_policies,
			log_level,
			policies::{GrowBackward, GrowForward},
			testing,
		},
	};

	#[allow(unused)]
	#[repr(align(256))]
	struct Align256([f32; 4 * 4]);

	#[test]
	fn test_small_stack_alloc_default_strategy() {
		test_log::env_logger::init();

		println!("{}", null_mut::<u8>().addr() - null_mut::<u8>().addr());

		let backing_allocator = unsafe { &FixedSizeAllocator::<{ Bytes::KiB(100).as_bytes() }>::new() };

		let allocator = LoggingAllocator::<_, log_level::Debug, log_level::Error>::new(backing_allocator);

		let layout = Layout::new::<[u8; 10]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe {
			allocator.deallocate(ptr.cast(), layout);
		});

		let layout = Layout::new::<[i32; 100]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe {
			allocator.deallocate(ptr.cast(), layout);
		});

		let layout = Layout::new::<[u64; 10]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe {
			allocator.deallocate(ptr.cast(), layout);
		});

		let layout = Layout::new::<[u128; 4]>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe {
			allocator.deallocate(ptr.cast(), layout);
		});

		#[cfg(target_arch = "x86_64")]
		{
			let layout = Layout::new::<[core::arch::x86_64::__m512i; 10]>();
			let ptr = allocator.allocate(layout).unwrap();
			defer!(unsafe {
				allocator.deallocate(ptr.cast(), layout);
			});
		}

		let layout = Layout::new::<Align256>();
		let ptr = allocator.allocate(layout).unwrap();
		defer!(unsafe {
			allocator.deallocate(ptr.cast(), layout);
		});

		println!();
	}

	// ============ Tests using shared harness ============

	#[test]
	fn test_fixed_allocator_basic_with_harness() {
		// ::test_log::env_logger::Builder::new()
		// 	.filter_level(log::LevelFilter::Debug)
		// 	.init();

		let alloc = unsafe { FixedSizeAllocator::<{ Bytes::KiB(8).as_bytes() }>::new() };
		debug!("Created FixedSizeAllocator at {:p}", &alloc);
		testing::test_allocator_basic(&alloc);
	}

	#[test]
	fn test_fixed_allocator_alignment_with_harness() {
		let alloc = unsafe { FixedSizeAllocator::<8192>::new() };
		testing::test_allocator_alignment(&alloc);
	}

	#[test]
	fn test_fixed_allocator_zeroed_with_harness() {
		let alloc = unsafe { FixedSizeAllocator::<4096>::new() };
		testing::test_allocator_zeroed(&alloc);
	}

	#[test]
	fn test_fixed_allocator_multiple_with_harness() {
		let alloc = unsafe { FixedSizeAllocator::<8192>::new() };
		testing::test_allocator_multiple(&alloc);
	}

	#[test]
	fn test_fixed_allocator_owns() {
		let alloc = unsafe { FixedSizeAllocator::<4096>::new() };
		testing::test_allocator_owns(&alloc);
	}

	#[test]
	fn test_fixed_allocator_usage() {
		let alloc = unsafe { FixedSizeAllocator::<4096>::new() };
		testing::test_allocator_usage(&alloc);
	}

	#[test]
	fn test_fixed_allocator_reset() {
		let mut alloc = unsafe { FixedSizeAllocator::<4096>::new() };
		testing::test_allocator_reset(&mut alloc);
	}

	#[test]
	fn test_fixed_allocator_stress() {
		let alloc = unsafe { FixedSizeAllocator::<{ 32 * 1024 }>::new() };
		testing::test_allocator_stress(&alloc, 100);
	}

	#[test]
	fn test_fixed_allocator_random_sizes() {
		let alloc = unsafe { FixedSizeAllocator::<{ 64 * 1024 }>::new() };
		testing::test_allocator_random_sizes(&alloc, 42, 30);
	}

	// ============ FixedBufferAllocator tests ============

	#[test]
	fn test_fixed_buffer_allocator_basic() {
		let alloc = FixedBufferAllocator::<Global>::new(4096).unwrap();
		testing::test_allocator_basic(&alloc);
	}

	#[test]
	fn test_fixed_buffer_allocator_zeroed() {
		let alloc = FixedBufferAllocator::<Global>::zeroed(4096).unwrap();
		testing::test_allocator_zeroed(&alloc);
	}

	#[test]
	fn test_fixed_buffer_allocator_owns() {
		let alloc = FixedBufferAllocator::<Global>::new(4096).unwrap();
		testing::test_allocator_owns(&alloc);
	}

	#[test]
	fn test_fixed_buffer_allocator_usage() {
		let alloc = FixedBufferAllocator::<Global>::new(4096).unwrap();

		let initial_remaining = alloc.remaining();
		assert_eq!(alloc.capacity(), 4096);

		let layout = Layout::from_size_align(128, 8).unwrap();
		let _ptr = alloc.allocate(layout).unwrap();

		assert!(
			alloc.remaining() < initial_remaining,
			"Remaining should decrease after allocation"
		);
	}

	#[test]
	fn test_fixed_buffer_allocator_reset() {
		let mut alloc = FixedBufferAllocator::<Global>::new(4096).unwrap();

		let layout = Layout::from_size_align(256, 8).unwrap();
		let _ptr = alloc.allocate(layout).unwrap();

		let used_before = alloc.used();
		assert!(used_before > 0);

		alloc.reset(ResetHint::RetainCapacity).unwrap();

		assert!(alloc.used() < used_before, "Used should decrease after reset");
	}

	// ============ BorrowedBufferAllocator tests ============

	#[test]
	fn test_borrowed_buffer_allocator_basic() {
		let mut buffer = [0u8; 4096];
		let storage = Storage::new(&mut buffer);
		let alloc = LocalBorrowedBufferAllocator::<GrowForward>::new(storage);

		testing::test_allocator_basic(&alloc);
	}

	#[test]
	fn test_borrowed_buffer_allocator_alignment() {
		let mut buffer = [0u8; 8192];
		let storage = Storage::new(&mut buffer);
		let alloc = LocalBorrowedBufferAllocator::<GrowForward>::new(storage);

		testing::test_allocator_alignment(&alloc);
	}

	#[test]
	fn test_borrowed_buffer_allocator_owns() {
		let mut buffer = [0u8; 4096];
		let storage = Storage::new(&mut buffer);
		let alloc = LocalBorrowedBufferAllocator::<GrowForward>::new(storage);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = alloc.allocate(layout).unwrap();

		assert!(alloc.owns(ptr.cast(), layout), "Should own allocated pointer");

		// Foreign pointer
		let other: u64 = 42;
		let foreign = NonNull::from(&other).cast::<u8>();
		assert!(
			!alloc.owns(foreign, Layout::new::<u64>()),
			"Should not own foreign pointer"
		);

		unsafe { alloc.deallocate(ptr.cast(), layout) };
	}

	// ============ Thread-safe allocator tests ============

	#[test]
	fn test_shared_fixed_buffer_allocator_basic() {
		let alloc = SharedFixedBufferAllocator::<Global, GrowForward>::new(4096 * 4).unwrap();
		testing::test_allocator_basic(&alloc);
	}

	#[test]
	fn test_shared_borrowed_buffer_allocator_basic() {
		let mut buffer = [0u8; 4096 * 4];
		let storage = Storage::new(&mut buffer);
		let alloc = SharedBorrowedBufferAllocator::<GrowForward>::new(storage);

		testing::test_allocator_basic(&alloc);
	}

	// ============ Edge case tests ============

	#[test]
	fn test_fixed_allocator_exact_capacity() {
		// Test allocating exactly the capacity
		let alloc = unsafe { FixedSizeAllocator::<1024>::new() };

		// Should be able to allocate up to capacity
		let layout = Layout::from_size_align(512, 8).unwrap();
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();

		// Should fail when out of space
		let result = alloc.allocate(layout);
		assert!(result.is_err(), "Should fail when out of capacity");

		unsafe {
			alloc.deallocate(ptr1.cast(), layout);
			alloc.deallocate(ptr2.cast(), layout);
		}
	}

	#[test]
	fn test_fixed_allocator_overflow_returns_error() {
		let alloc = unsafe { FixedSizeAllocator::<256>::new() };

		// Try to allocate more than capacity
		let layout = Layout::from_size_align(512, 8).unwrap();
		let result = alloc.allocate(layout);

		assert!(result.is_err(), "Should return error when allocation exceeds capacity");
	}

	#[test]
	fn test_fixed_allocator_all_slots_allocatable_with_reset() {
		let mut alloc = unsafe { FixedSizeAllocator::<1024>::new() };

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Allocate until full
		let mut count = 0;
		while Allocator::allocate(&alloc, layout).is_ok() {
			count += 1;
			if count > 100 {
				break; // Safety limit
			}
		}

		assert!(count > 0, "Should have allocated at least once");

		// Reset and allocate again
		alloc.reset(ResetHint::RetainCapacity).unwrap();

		let mut count2 = 0;
		while alloc.allocate(layout).is_ok() {
			count2 += 1;
			if count2 > 100 {
				break;
			}
		}

		assert_eq!(count, count2, "Should allocate same number after reset");
	}

	#[test]
	fn test_fixed_allocator_grow_forward() {
		let mut buffer = [0u8; 4096];
		let storage = Storage::new(&mut buffer);
		let alloc = LocalBorrowedBufferAllocator::<GrowForward>::new(storage);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();

		// In grow-forward mode, ptr2 should be at higher address than ptr1
		assert!(
			ptr2.as_ptr().cast::<u8>() as usize > ptr1.as_ptr().cast::<u8>() as usize,
			"Second allocation should be at higher address in grow-forward mode"
		);
	}

	#[test]
	fn test_fixed_allocator_grow_backward() {
		let mut buffer = [0u8; 4096];
		let storage = Storage::new(&mut buffer);
		let alloc = BorrowedBufferAllocator::<fixed_policies::Local, GrowBackward>::new(storage);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr1 = alloc.allocate(layout).unwrap();
		let ptr2 = alloc.allocate(layout).unwrap();

		// In grow-backward mode, ptr2 should be at lower address than ptr1
		assert!(
			(ptr2.as_ptr().cast::<u8>() as usize) < (ptr1.as_ptr().cast::<u8>() as usize),
			"Second allocation should be at lower address in grow-backward mode"
		);
	}

	#[test]
	fn test_fixed_allocator_marker_restore() {
		let alloc = unsafe { FixedSizeAllocator::<4096>::new() };

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Create marker at initial state
		let marker = alloc.create_marker();

		// Allocate some memory
		let _ptr1 = alloc.allocate(layout).unwrap();
		let _ptr2 = alloc.allocate(layout).unwrap();

		let used_after_allocs = alloc.used();
		assert!(used_after_allocs > 0);

		// Restore to marker
		unsafe { alloc.reset_to_marker(marker) };

		// Should be back to original state
		assert!(alloc.used() < used_after_allocs, "Should restore to marker state");
	}
}
