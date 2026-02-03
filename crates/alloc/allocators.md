## Allocators

- [x] Arena/Linear
- [] Stack
- [] Small Stack
- [] Double Ended Stack
- [x] Pool
- [] Free List
- [] Buddy
- [] Segregated
- [] Page
- [x] Fixed Size/Fixed Buffer
- [x] Logging
- [] Tracking
- [] Slab
- [] Thread Safe
- [] Thread Local
- [] TLSF
- [] Hoard
- [] TCMalloc
- [] Jemalloc
- [] Mimalloc
- [] Dlmalloc
- [] Nedmalloc
- [] ptmalloc
- [] rpmalloc

- [x] Linear Allocator
- [] Stack Allocator (without LIFO)
- [] Stack Allocator (with LIFO)
- [] Double-Ended Stack Allocator
- [x] Pool Allocator
- [] Chunk Allocator
- [] Free List Allocator
- [] Buddy Allocator
- [] Ring Allocator
- [] Growing Allocator
- [] Sequential Allocator
- [] TLS Allocator
- [] Small Allocator

## References

Since we break our allocator into multiple traits we have the main Allocator trait here.
For an Allocator to be equal to Blueprint Engine's Allocator it must implement the following traits:

- Allocator: for all methods below
- Display: Equivaled to `name()`
- Debug: For the same reason as Display but also to get more info with debugging (equivalent to `PrintStats(OutputRedirector &output)`)
- Usage: Returns stats about the allocator like total allocated, peak allocated, etc.
- Owned: To validate ownership of pointers

- https://www.kxxt.dev/blog/fully-dynamically-linked-rust-binary/
- [So you want custom allocator support in your C library](https://nullprogram.com/blog/2023/12/17/)

- https://indiegamedev.net/2022/03/27/custom-c20-memory-allocators-for-stl-containers/
- https://indiegamedev.net/2020/05/19/an-entity-component-system-with-data-locality-in-cpp/

### Implementation

- https://dlang.org/library/std/experimental/allocator.html
- https://github.com/FelixPetriconi/AllocatorBuilder
- https://github.com/lukaszlaszko/allocators

### Ogre3D

- https://github.com/OGRECave/ogre/blob/master/OgreMain/include/OgreMemoryAllocatorConfig.h

- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreMemoryAllocatorConfig.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreMemoryAllocatedObject.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreAlignedAllocator.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/src/OgreAlignedAllocator.cpp
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreMemoryStdAlloc.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreMemorySTLAllocator.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/include/OgreMemoryTracker.h
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/src/OgreMemoryTracker.cpp
- https://github.com/OGRECave/ogre-next/blob/master/OgreMain/src/OgreMemoryTrackAlloc.cpp

### Open3D Engine

- https://github.com/o3de/o3de/tree/development/Code/Framework/AzCore/AzCore/Memory

### Unity

- https://www.jacksondunstan.com/articles/5406
- https://docs.unity3d.com/6000.1/Documentation/Manual/performance-native-allocators.html
- https://docs.unity3d.com/6000.2/Documentation/Manual/performance-memory-overview.html
- https://docs.unity3d.com/6000.2/Documentation/Manual/performance-managed-memory.html
- https://docs.unity3d.com/Packages/com.unity.collections@2.6/manual/allocator-custom-define.html

### Unreal Engine

- https://dev.epicgames.com/documentation/en-us/unreal-engine/API/Runtime/Core#public
- https://ikrima.dev/ue4guide/engine-programming/memory/allocators-malloc/

### Cocos

- https://github.com/cocos/cocos-engine/blob/v3.8.8/native/cocos/base/threading/ThreadSafeLinearAllocator.h
- https://github.com/cocos/cocos-engine/blob/v3.8.8/native/cocos/base/threading/ThreadSafeLinearAllocator.cpp

### Other

- https://learn.microsoft.com/en-us/cpp/standard-library/allocators-header?view=msvc-170
- https://github.com/tiagovcosta/aquaengine/tree/master/AquaEngine/Core/Allocators
- https://github.com/rampantpixels/rpmalloc
- https://github.com/Microsoft/snmalloc
- https://github.com/microsoft/mimalloc
- https://github.com/bytemaster/fc_malloc
