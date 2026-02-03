-   HandleMap

    -   https://gamedev.net/tutorials/programming/general-and-gameplay-programming/game-engine-containers-handle_map-r4495/
    -   https://github.com/id-Software/DOOM-3-BFG/blob/master/neo/framework/DeclManager.h

-   Arena

    -   https://docs.rs/typed-arena/latest/typed_arena/index.html

-   Stack. A container that supports the last-in-first-out (LIFO) model for adding and removing elements, also known as push/pop (e.g. std::stack).

-   Queue. A container that supports the first-in-first-out (FIFO) model for adding and removing elements (e.g., std::queue).

-   Deque. A double-ended queue—supports efficient insertion and removal at both ends of the array (e.g., std::deque).

-   Tree. A container in which elements are grouped hierarchically. Each element (node) has zero or one parent and zero or more children. A tree is a special case of a DAG (see below).

-   Binary search tree (BST). A tree in which each node has at most two children, with an order property to keep the nodes sorted by some welldefined criteria. There are various kinds of binary search trees, including red-black trees, splay trees, AVL trees, etc.

-   Binary heap. A binary tree that maintains itself in sorted order, much like a binary search tree, via two rules: the shape property, which specifies that the tree must be fully filled and that the last row of the tree is filled from left to right; and the heap property, which states that every node is, by some user-defined criterion, “greater than” or “equal to” all of its children.

-   Priority queue. A container that permits elements to be added in any order and then removed in an order defined by some property of the elements themselves (i.e., their priority). A priority queue is typically implemented as a heap (e.g., std::priority_queue), but other implementations are possible. A priority queue is a bit like a list that stays sorted at all times, except that a priority queue only supports retrieval of the highest-priority element, and it is rarely implemented as a list under the hood.

-   Dictionary. A table of key-value pairs. A value can be “looked up” efficiently given the corresponding key. A dictionary is also known as a map or hash table, although technically a hash table is just one possible implementation of a dictionary (e.g., std::map, std::hash_map).

-   Set. A container that guarantees that all elements are unique according to some criteria. A set acts like a dictionary with only keys, but no values.

-   Graph. A collection of nodes connected to one another by unidirectional or bidirectional pathways in an arbitrary pattern.

-   Directed acyclic graph (DAG). A collection of nodes with unidirectional (i.e., directed) interconnections, with no cycles (i.e., there is no nonempty path that starts and ends on the same node).
