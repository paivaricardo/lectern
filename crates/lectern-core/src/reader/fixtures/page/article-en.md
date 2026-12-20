<!--
SPDX-FileCopyrightText: 2026 Ricardo Paiva
SPDX-License-Identifier: GPL-3.0-or-later
-->

# Notes on a small queue

A queue is the humblest of data structures, and the one that explains the most about *waiting*. This
article follows one from a counter to a kernel, with a detour through ~~guessing~~ measuring.[^a]

## Why a ring

A ring buffer of size `n` never moves its items: only two indexes move.[^b] The cost of a push or a pop
is constant, which is what an audio callback wants. The index of the next write is

$$
w_{k+1} = (w_k + 1) \bmod n
$$

and the number of items is $w - r \pmod n$, which is the part that most first versions get wrong.

```python
class Ring:
    def __init__(self, n):
        self.items = [None] * n
        self.read = self.write = 0

    def push(self, item):  # raises if full
        if (self.write + 1) % len(self.items) == self.read:
            raise OverflowError("full")
        self.items[self.write] = item
        self.write = (self.write + 1) % len(self.items)
```

### What the numbers say

| Queue | Push | Pop | Memory |
| --- | --- | --- | --- |
| Linked list | O(1) | O(1) | n pointers |
| Ring buffer | O(1) | O(1) | fixed |
| Two stacks | O(1) amortised | O(1) amortised | 2n |

![A ring with eight slots, three of them full](https://example.org/figures/ring.svg "The ring")

Read the [original post](https://example.org/queues/ring#slots) or write to
<https://example.org/contact> or to <mailto:queues@example.org>.

* First, a counter.
* Then a ring:
  * with a fixed size;
  * with a power of two for a size.
* Last, a kernel.

[^a]: Measuring is the only way to know where a queue waits.
[^b]: This is the whole trick, and it is why the code above has no `pop`.
