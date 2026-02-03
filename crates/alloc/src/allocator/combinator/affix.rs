use saga_core::{alloc::Layout, marker::PhantomData, num::NonZero, ptr::NonNull};

use saga_core::{
	cmp::usize,
	mem::{self, Alignment},
	ptr,
};

use crate::{
	AllocError,
	Allocator,
	Global,
	Resettable,
	SizedTypeProperties,
	allocator::{Owning, Usage},
};

/// A trait that defines a policy for generating headers and footers for an allocation.
/// This allows for creating reusable affix strategies (e.g., for debugging, metadata).
pub trait AffixPolicy {
	/// The type of the parent allocator.
	type Parent;
	/// The type of the header to be prefixed to an allocation.
	type Header: Sized;
	/// The type of the footer to be suffixed to an allocation.
	type Footer: Sized;

	/// Generates the header for an allocation with the given layout.
	fn create_header(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Header;

	/// Generates the footer for an allocation with the given layout.
	fn create_footer(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Footer;
}

// There are 2 ways to implement an affix allocator:
// 1. Having generator functions for prefix and suffix that take a pointer and layout, and have the prefix and suffix allways be initialized.
// 2. Having the prefix and suffix be **uninitialized** and leaving the responsibility to the user by providing helper methods.

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AffixAllocator<A, P> {
	pub parent: A,
	pub policy: P,
}

impl<A, P> AffixAllocator<A, P> {
	#[inline(always)]
	pub fn new(parent: A) -> Self
	where
		P: Default,
	{
		Self::with_policy(parent, P::default())
	}

	#[inline(always)]
	pub const fn with_policy(parent: A, policy: P) -> Self { Self { parent, policy } }
}

// impl<A, P> AffixAllocator<A, P> {
// 	#[inline(always)]
// 	pub const fn parent(&self) -> &A { &self.parent }

// 	#[inline(always)]
// 	pub const fn parent_mut(&mut self) -> &mut A { &mut self.parent }

// 	#[inline(always)]
// 	pub const fn policy(&self) -> &P { &self.policy }
// }

impl<A, P: AffixPolicy<Parent = A>> AffixAllocator<A, P> {
	/// Retrieves a shared reference to the header of a given allocation.
	///
	/// # Safety
	///
	/// - The caller MUST guarantee that `ptr` was allocated by this `AffixAllocator` instance.
	/// - The `layout` MUST be the same layout that was used during allocation.
	/// - Since this returns a shared reference, the caller MUST ensure that only **shared** references
	///   to the header exist while this reference is alive.
	pub unsafe fn header<'a>(&self, user_ptr: NonNull<u8>, layout: Layout) -> &'a P::Header {
		debug_assert!(
			self.combined_layout(layout).is_some(),
			"Layout {layout:?} invalid, did you provide the correct layout?"
		);
		// SAFETY: Since we already allocated the combined layout successfully before, this MUST succeed.
		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		let header_ptr = unsafe { user_ptr.sub(combined_layout.user_offset).cast::<P::Header>() };

		unsafe { header_ptr.as_ref() }
	}

	/// Retrieves a shared reference to the footer of a given allocation.
	///
	/// # Safety
	/// - The caller MUST guarantee that `ptr` was allocated by this `AffixAllocator` instance.
	/// - The `layout` MUST be the same layout that was used during allocation.
	/// - Since this returns a shared reference, the caller MUST ensure that only **shared** references
	///   to the footer exist while this reference is alive.
	pub unsafe fn footer<'a>(&self, user_ptr: NonNull<u8>, layout: Layout) -> &'a P::Footer {
		// SAFETY: Since we already allocated the combined layout successfully before, this MUST succeed.
		debug_assert!(
			self.combined_layout(layout).is_some(),
			"Layout {layout:?} invalid, did you provide the correct layout?"
		);
		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		let footer_ptr = unsafe {
			user_ptr
				.sub(combined_layout.user_offset)
				.add(combined_layout.footer_offset)
				.cast::<P::Footer>()
		};

		unsafe { footer_ptr.as_ref() }
	}

	/// Retrieves a mutable reference to the header of a given allocation.
	///
	/// # Safety
	///
	/// - The caller MUST guarantee that `ptr` was allocated by this `AffixAllocator` instance.
	/// - The `layout` MUST be the same layout that was used during allocation.
	/// - Since this returns a mutable reference, the caller MUST ensure that no other references (mutable or immutable)
	///   to the header exist while this reference is alive.
	pub unsafe fn get_header_mut<'a>(&self, user_ptr: NonNull<u8>, layout: Layout) -> &'a mut P::Header {
		debug_assert!(
			self.combined_layout(layout).is_some(),
			"Layout {layout:?} invalid, did you provide the correct layout?"
		);
		// SAFETY: Since we already allocated the combined layout successfully before, this MUST succeed.
		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		let mut header_ptr = unsafe { user_ptr.sub(combined_layout.user_offset) }.cast::<P::Header>();
		unsafe { header_ptr.as_mut() }
	}

	/// Retrieves a mutable reference to the footer of a given allocation.
	///
	/// # Safety
	/// - The caller MUST guarantee that `ptr` was allocated by this `AffixAllocator` instance.
	/// - The `layout` MUST be the same layout that was used during allocation.
	/// - Since this returns a mutable reference, the caller MUST ensure that no other references (mutable or immutable)
	///   to the footer exist while this reference is alive.
	pub unsafe fn get_footer_mut<'a>(&self, user_ptr: NonNull<u8>, layout: Layout) -> &'a mut P::Footer {
		// SAFETY: Since we already allocated the combined layout successfully before, this MUST succeed.
		debug_assert!(
			self.combined_layout(layout).is_some(),
			"Layout {layout:?} invalid, did you provide the correct layout?"
		);
		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		let mut footer_ptr =
			unsafe { user_ptr.sub(combined_layout.user_offset).add(combined_layout.footer_offset) }.cast::<P::Footer>();
		unsafe { footer_ptr.as_mut() }
	}

	pub fn actual_layout(&self, layout: Layout) -> Option<Layout> { self.combined_layout(layout).map(|l| l.layout) }

	/// A helper function to calculate the combined layout for `[Header | UserData | Footer]`
	/// and the offset at which the user's data begins.
	fn combined_layout(&self, user_layout: Layout) -> Option<ActualLayout> {
		let (layout, user_offset) = Layout::new::<P::Header>().extend(user_layout).ok()?;
		let (layout, footer_offset) = layout.extend(Layout::new::<P::Footer>()).ok()?;

		Some(ActualLayout {
			layout: layout.pad_to_align(),
			user_offset,
			footer_offset,
		})
	}

	#[inline(always)]
	const fn actual_alllocation(ptr: NonNull<u8>) -> NonNull<u8> {
		unsafe { ptr.cast::<u8>().byte_sub(P::Header::SIZE) }
	}

	#[inline(always)]
	const fn actual_allocation_layout(layout: Layout) -> Layout {
		unsafe {
			Layout::from_size_align_unchecked(
				Self::actual_allocation_size(layout.size()),
				usize::max(
					usize::max(layout.align(), const { P::Header::ALIGNMENT.as_usize() }),
					const { P::Footer::ALIGNMENT.as_usize() },
				),
			)
		}
	}

	#[inline(always)]
	const fn actual_allocation_size(size: usize) -> usize {
		match P::Footer::IS_ZST {
			true => size + P::Header::SIZE,
			false => mem::round_up_to(size + P::Header::SIZE, P::Footer::ALIGNMENT).unwrap() + P::Footer::SIZE,
		}
	}
}

impl<A: Allocator, P: AffixPolicy<Parent = A>> AffixAllocator<A, P> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let combined_layout = self.combined_layout(layout).ok_or(AllocError)?;

		let ptr = match zeroed {
			true => self.parent.allocate_zeroed(combined_layout.layout),
			false => self.parent.allocate(combined_layout.layout),
		}?;

		let user_ptr =
			NonNull::slice_from_raw_parts(unsafe { ptr.cast::<u8>().byte_add(P::Header::SIZE) }, layout.size());
		assert!(ptr::is_aligned_to(user_ptr.as_ptr(), Alignment::from_layout(&layout)));

		if !P::Header::IS_ZST {
			debug_assert!(ptr::is_aligned_to(ptr.as_ptr(), P::Header::ALIGNMENT));
			// Generate and write the header
			let header = ptr.cast::<P::Header>();
			unsafe { header.write(self.policy.create_header(&self.parent, user_ptr.cast::<u8>(), layout)) };
		}

		if !P::Footer::IS_ZST {
			debug_assert!(ptr::is_aligned_to(ptr.as_ptr(), P::Footer::ALIGNMENT));
			let footer = unsafe { ptr.byte_add(combined_layout.footer_offset).cast::<P::Footer>() };
			unsafe { footer.write(self.policy.create_footer(&self.parent, user_ptr.cast::<u8>(), layout)) };
		}

		Ok(user_ptr)
	}

	unsafe fn reallocate(
		&self,
		data_ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		let (ptr, old_layout, new_layout) = (
			Self::actual_alllocation(data_ptr),
			Self::actual_allocation_layout(old_layout),
			Self::actual_allocation_layout(new_layout),
		);

		let ptr = unsafe {
			match zeroed {
				true => self.parent.grow_zeroed(ptr, old_layout, new_layout),
				false => self.parent.grow(ptr, old_layout, new_layout),
			}?
		};

		Ok(NonNull::slice_from_raw_parts(
			unsafe { ptr.cast::<u8>().byte_add(P::Header::SIZE) },
			new_layout.size(),
		))
	}

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError> {
		let (ptr, layout) = (Self::actual_alllocation(ptr), Self::actual_allocation_layout(layout));
		match zeroed {
			true => unsafe { self.parent.resize_zeroed(ptr, layout, new_size) },
			false => unsafe { self.parent.resize(ptr, layout, new_size) },
		}
	}
}

unsafe impl<A: Allocator, P: AffixPolicy<Parent = A>> Allocator for AffixAllocator<A, P> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	unsafe fn deallocate(&self, data_ptr: NonNull<u8>, layout: Layout) {
		// let affix = unsafe { self.affix(NonNull::slice_from_raw_parts(data_ptr, layout.size())) };

		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		let header = unsafe { data_ptr.sub(combined_layout.user_offset).cast::<P::Header>() };
		let footer = unsafe { data_ptr.add(combined_layout.footer_offset).cast::<P::Footer>() };

		if const { core::mem::needs_drop::<P::Header>() } {
			unsafe { header.drop_in_place() };
		}

		if const { core::mem::needs_drop::<P::Footer>() } {
			unsafe { footer.drop_in_place() };
		}

		unsafe {
			self.parent.deallocate(
				Self::actual_alllocation(data_ptr),
				Self::actual_allocation_layout(layout),
			)
		};
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, false) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, true) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}
}

impl<A: Owning, P: AffixPolicy<Parent = A>> Owning for AffixAllocator<A, P> {
	#[inline(always)]
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		// let affix = unsafe { self.affix(NonNull::slice_from_raw_parts(ptr, layout.size())) };
		let combined_layout = unsafe { self.combined_layout(layout).unwrap_unchecked() };
		self.parent
			.owns(unsafe { ptr.sub(combined_layout.user_offset) }, combined_layout.layout)
	}
}

impl<A: Resettable, P: AffixPolicy<Parent = A> + Resettable> Resettable for AffixAllocator<A, P> {
	#[inline(always)]
	fn reset(&mut self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		self.policy.reset(mode)?;
		self.parent.reset(mode)
	}

	#[inline(always)]
	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		unsafe { self.policy.reset_unchecked(mode) }?;
		unsafe { self.parent.reset_unchecked(mode) }
	}
}

impl<A: Usage, P> Usage for AffixAllocator<A, P> {
	#[inline(always)]
	fn capacity(&self) -> usize { self.parent.capacity() }

	#[inline(always)]
	fn used(&self) -> usize { self.parent.used() }

	#[inline(always)]
	fn remaining(&self) -> usize { self.parent.remaining() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ActualLayout {
	layout: Layout,
	user_offset: usize,
	footer_offset: usize,
}

/// A simple, internal affix policy that just uses the `Default` trait.
#[derive(Default, Clone, Copy)]
pub struct DefaultAffix<H, F, A = Global>(PhantomData<(A, H, F)>);

impl<H: Default, F: Default, A> AffixPolicy for DefaultAffix<H, F, A> {
	type Parent = A;
	type Header = H;
	type Footer = F;

	#[inline(always)]
	fn create_header(&self, _parent: &Self::Parent, _ptr: NonNull<u8>, _layout: Layout) -> Self::Header { H::default() }

	#[inline(always)]
	fn create_footer(&self, _parent: &Self::Parent, _ptr: NonNull<u8>, _layout: Layout) -> Self::Footer { F::default() }
}

pub struct FnAffix<A, H, F, PH, PF>
where
	PH: Fn(&A, NonNull<u8>, Layout) -> H,
	PF: Fn(&A, NonNull<u8>, Layout) -> F,
{
	create_header: PH,
	create_footer: PF,
	_marker: PhantomData<(A, H, F)>,
}

impl<A, H, F, PH, PF> FnAffix<A, H, F, PH, PF>
where
	PH: Fn(&A, NonNull<u8>, Layout) -> H,
	PF: Fn(&A, NonNull<u8>, Layout) -> F,
{
	#[inline(always)]
	pub const fn new(create_header: PH, create_footer: PF) -> Self {
		Self {
			create_header,
			create_footer,
			_marker: PhantomData,
		}
	}
}

impl<A, H, F, PH, PF> AffixPolicy for FnAffix<A, H, F, PH, PF>
where
	PH: Fn(&A, NonNull<u8>, Layout) -> H,
	PF: Fn(&A, NonNull<u8>, Layout) -> F,
{
	type Parent = A;
	type Header = H;
	type Footer = F;

	#[inline(always)]
	fn create_header(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Header {
		(self.create_header)(parent, ptr, layout)
	}

	#[inline(always)]
	fn create_footer(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Footer {
		(self.create_footer)(parent, ptr, layout)
	}
}

#[cfg(test)]
mod tests {
	use saga_core::{alloc::Layout, cell::Cell};

	use super::*;
	use crate::Allocator;

	#[test]
	fn test_affix_allocator() {
		use crate::{Global, allocator::combinator::AffixAllocator};

		#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
		struct Header {
			// Example prefix data
			data: u64,
		}

		let allocator = AffixAllocator::<Global, DefaultAffix<Header, (), _>>::new(Global);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = Allocator::allocate(&allocator, layout).unwrap();

		assert!(ptr.len() >= 64);
		assert!(ptr::is_aligned_to(ptr.as_ptr(), 8.try_into().unwrap()));

		assert_eq!(
			*unsafe { allocator.get_header_mut(ptr.cast::<u8>(), layout) },
			Default::default()
		);
		assert_eq!(*unsafe { allocator.get_footer_mut(ptr.cast::<u8>(), layout) }, ());

		unsafe { allocator.deallocate(ptr.cast(), layout) };

		let counter = Cell::new(0);
		let allocator = AffixAllocator::<Global, _>::with_policy(
			Global,
			FnAffix::new(
				|_, ptr, layout| Header {
					data: counter.replace(counter.get() + 1),
				},
				|_, _, _| (),
			),
		);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = Allocator::allocate(&allocator, layout).unwrap();

		assert!(ptr.len() >= 64);
		assert!(ptr::is_aligned_to(ptr.as_ptr(), 8.try_into().unwrap()));

		assert_eq!(
			*unsafe { allocator.get_header_mut(ptr.cast::<u8>(), layout) },
			Default::default()
		);
		assert_eq!(*unsafe { allocator.get_footer_mut(ptr.cast::<u8>(), layout) }, ());

		unsafe { allocator.deallocate(ptr.cast(), layout) };
	}
}
