pub struct BlockAllocator<A: super::Allocator> {
	alloc: A,
}

impl<A: super::Allocator> BlockAllocator<A> {}
