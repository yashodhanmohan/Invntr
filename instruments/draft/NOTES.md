# draft: notes

## Version 0.1.3 (11 December 2026, issue #5)

The `fea.*` commands use the same solver as `fea2d`, which now factorises on one thread: the
split across threads changed the order of the sums, and with it the last digits. The known
answers give the same bits at 1 thread and at 12 (Mac). Between a Mac and a Linux machine the
`fea.*` readings still differ in their last digits (measured: up to $10^{-13}$ relative), because
the solver picks its vector code by processor; see `fea2d`'s notes. The manifest now also gives
each convergence point's `slope` a band of $2 \times 10^{-9}$ near zero, because a slope at or
below $10^{-9}$ is written as 0 and two machines can fall on either side of that edge (see `fea2d`'s
notes).
