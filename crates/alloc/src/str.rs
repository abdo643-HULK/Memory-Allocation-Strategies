use saga_core::borrow::{Borrow, BorrowMut};

use crate::{Allocator, borrow::ToOwnedIn, boxed::Box, string::String};

#[must_use]
#[inline]
pub unsafe fn from_boxed_utf8_unchecked<A: Allocator>(v: Box<[u8], A>) -> Box<str, A> {
	let (ptr, alloc) = Box::into_raw_with_allocator(v);
	unsafe { Box::from_raw_in(ptr as *mut str, alloc) }
}

pub trait AllocStrEx {
	// #[rustc_allow_incoherent_impl]
	#[must_use = "`self` will be dropped if the result is not used"]
	#[inline]
	fn into_string<A: Allocator>(str: Box<str, A>) -> String<A> { str.into_string() }
}

impl AllocStrEx for str {}

impl<A: Allocator> Box<str, A> {
	#[must_use = "`self` will be dropped if the result is not used"]
	#[inline]
	fn into_string(self) -> String<A> { unsafe { String::from_utf8_unchecked(Box::<[u8], A>::from(self).into_vec()) } }
}

impl<A: Allocator> Borrow<str> for String<A> {
	#[inline]
	fn borrow(&self) -> &str { &self[..] }
}

impl<A: Allocator> BorrowMut<str> for String<A> {
	#[inline]
	fn borrow_mut(&mut self) -> &mut str { &mut self[..] }
}

#[cfg(not(no_global_oom_handling))]
impl ToOwnedIn for str {
	type Owned<A: Allocator> = String<A>;

	#[inline]
	fn to_owned_in<A: Allocator>(&self, alloc: A) -> Self::Owned<A> {
		unsafe { String::from_utf8_unchecked(self.as_bytes().to_owned_in(alloc)) }
	}

	#[inline]
	fn clone_into_in<A: Allocator>(&self, target: &mut String<A>, _alloc: A) {
		target.clear();
		target.push_str(self);
	}
}
