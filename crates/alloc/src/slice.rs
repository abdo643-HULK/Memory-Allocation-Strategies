use saga_core::{
	borrow::{Borrow, BorrowMut},
	ops,
};

use crate::{Allocator, Vec, allocator::Global, borrow::ToOwnedIn, boxed::Box};

impl<T, A: Allocator> Borrow<[T]> for Vec<T, A> {
	#[inline]
	fn borrow(&self) -> &[T] { &self[..] }
}

impl<T, A: Allocator> BorrowMut<[T]> for Vec<T, A> {
	#[inline]
	fn borrow_mut(&mut self) -> &mut [T] { &mut self[..] }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone> ToOwnedIn for [T] {
	type Owned<A: Allocator> = Vec<T, A>;

	#[inline]
	fn to_owned_in<A: Allocator>(&self, alloc: A) -> Self::Owned<A> {
		<Self as AllocSliceExt<T>>::to_vec_in(self, alloc)
	}

	#[inline]
	fn clone_into_in<A: Allocator>(&self, target: &mut Vec<T, A>, _alloc: A) {
		SpecCloneIntoVec::clone_into(self, target);
	}
}

pub trait AllocSliceExt<T> {
	#[inline]
	fn to_vec(&self) -> Vec<T>
	where
		T: Clone,
	{
		self.to_vec_in(Global)
	}

	fn to_vec_in<A: Allocator>(&self, alloc: A) -> Vec<T, A>
	where
		T: Clone;

	#[inline]
	fn into_vec<A: Allocator>(boxed: Box<[T], A>) -> Vec<T, A> { boxed.into_vec() }
}

impl<T> AllocSliceExt<T> for [T] {
	#[inline]
	fn to_vec_in<A: Allocator>(&self, alloc: A) -> Vec<T, A>
	where
		T: Clone,
	{
		return T::to_vec(self, alloc);

		#[cfg(not(no_global_oom_handling))]
		pub trait ConvertVec {
			fn to_vec<A: Allocator>(s: &[Self], alloc: A) -> Vec<Self, A>
			where
				Self: Sized;
		}

		#[cfg(not(no_global_oom_handling))]
		impl<T: Clone> ConvertVec for T {
			#[inline]
			// default
			fn to_vec<A: Allocator>(s: &[Self], alloc: A) -> Vec<Self, A> {
				struct DropGuard<'a, T, A: Allocator> {
					vec: &'a mut Vec<T, A>,
					num_init: usize,
				}
				impl<'a, T, A: Allocator> Drop for DropGuard<'a, T, A> {
					#[inline]
					fn drop(&mut self) {
						// SAFETY:
						// items were marked initialized in the loop below
						unsafe {
							self.vec.set_len(self.num_init);
						}
					}
				}
				let mut vec = Vec::new_in(alloc);
				vec.reserve(s.len());

				let mut guard = DropGuard {
					vec: &mut vec,
					num_init: 0,
				};
				let slots = guard.vec.spare_capacity_mut();
				// .take(slots.len()) is necessary for LLVM to remove bounds checks
				// and has better codegen than zip.
				for (i, b) in s.iter().enumerate().take(slots.len()) {
					guard.num_init = i;
					slots[i].write(b.clone());
				}
				core::mem::forget(guard);
				// SAFETY:
				// the vec was allocated and initialized above to at least this length.
				unsafe { vec.set_len(s.len()) };

				vec
			}
		}

		// #[cfg(not(no_global_oom_handling))]
		// impl<T: Copy> ConvertVec for T {
		// 	#[inline]
		// 	fn to_vec<A: Allocator>(s: &[Self], alloc: A) -> Vec<Self, A> {
		// 		let mut v = Vec::with_capacity_in(s.len(), alloc);
		// 		// SAFETY:
		// 		// allocated above with the capacity of `s`, and initialize to `s.len()` in
		// 		// ptr::copy_to_non_overlapping below.
		// 		unsafe {
		// 			s.as_ptr().copy_to_nonoverlapping(v.as_mut_ptr(), s.len());
		// 			v.set_len(s.len());
		// 		}
		// 		v
		// 	}
		// }
	}
}

impl<T, A: Allocator> Box<[T], A> {
	pub fn into_vec(self) -> Vec<T, A> {
		unsafe {
			let len = self.len();
			let (b, alloc) = Box::into_raw_with_allocator(self);
			Vec::from_raw_parts_in(b as *mut T, len, len, alloc)
		}
	}
}

// Specializable trait for implementing ToOwned::clone_into. This is
// public in the crate and has the Allocator parameter so that
// vec::clone_from use it too.
#[cfg(not(no_global_oom_handling))]
pub(crate) trait SpecCloneIntoVec<T, A: Allocator> {
	fn clone_into(&self, target: &mut Vec<T, A>);
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator> SpecCloneIntoVec<T, A> for [T] {
	// default
	fn clone_into(&self, target: &mut Vec<T, A>) {
		// drop anything in target that will not be overwritten
		target.truncate(self.len());

		// target.len <= self.len due to the truncate above, so the
		// slices here are always in-bounds.
		let (init, tail) = self.split_at(target.len());

		// reuse the contained values' allocations/resources.
		target.clone_from_slice(init);
		target.extend_from_slice(tail);
	}
}

// #[cfg(not(no_global_oom_handling))]
// impl<T: Copy, A: Allocator> SpecCloneIntoVec<T, A> for [T] {
// 	fn clone_into(&self, target: &mut Vec<T, A>) {
// 		target.clear();
// 		target.extend_from_slice(self);
// 	}
// }
