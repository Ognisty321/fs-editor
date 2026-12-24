//! Work split over the machine's cores with scoped threads, for what a heavily typeset script
//! makes long: hundreds of thousands of lines of kilobytes each to parse, write or hash. A small
//! job runs where it is called, so an ordinary script never starts a thread.

use std::sync::{Mutex, PoisonError};

/// The most threads one job is split over: past this the lines' allocations wait for each other
/// more than the threads gain.
const MAX_THREADS: usize = 8;

/// How many threads a job of `len` items gets when each is to have at least `min_chunk` of them.
fn threads(len: usize, min_chunk: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.min(MAX_THREADS).min(len / min_chunk.max(1)).max(1)
}

/// The chunks for each thread. The threads take the next chunk as they finish one: with a single
/// chunk each, all would wait for the one whose lines are the longest or whose core is busy.
const CHUNKS_PER_THREAD: usize = 8;

/// `f(index of the chunk's first item, chunk)` over consecutive chunks of `items`, on several
/// threads when each is to have at least `min_chunk` items; the results in the chunks' order. A
/// panic in `f` is the caller's.
pub fn map_chunks<T: Sync, R: Send>(
    items: &[T],
    min_chunk: usize,
    f: impl Fn(usize, &[T]) -> R + Sync,
) -> Vec<R> {
    let n = threads(items.len(), min_chunk);
    if n < 2 {
        return vec![f(0, items)];
    }
    let size = items.len().div_ceil(n * CHUNKS_PER_THREAD);
    in_order(items.chunks(size), n, |k, chunk| f(k * size, chunk))
}

/// [`map_chunks`] over chunks `f` may change or take from.
pub fn map_chunks_mut<T: Send, R: Send>(
    items: &mut [T],
    min_chunk: usize,
    f: impl Fn(usize, &mut [T]) -> R + Sync,
) -> Vec<R> {
    let n = threads(items.len(), min_chunk);
    if n < 2 {
        return vec![f(0, items)];
    }
    let size = items.len().div_ceil(n * CHUNKS_PER_THREAD);
    in_order(items.chunks_mut(size), n, |k, chunk| f(k * size, chunk))
}

/// `f(number, job)` of every job on `threads` threads, this one among them.
fn in_order<J, R: Send>(
    jobs: impl Iterator<Item = J> + Send,
    threads: usize,
    f: impl Fn(usize, J) -> R + Sync,
) -> Vec<R> {
    let jobs = Mutex::new(jobs.enumerate());
    let work = || {
        let mut done = Vec::new();
        loop {
            let job = jobs.lock().unwrap_or_else(PoisonError::into_inner).next();
            let Some((k, job)) = job else { return done };
            done.push((k, f(k, job)));
        }
    };
    let mut done = std::thread::scope(|s| {
        let others: Vec<_> = (1..threads).map(|_| s.spawn(work)).collect();
        let mut done = work();
        for other in others {
            match other.join() {
                Ok(more) => done.extend(more),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_unstable_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_come_back_in_order_whatever_the_split() {
        let items: Vec<usize> = (0..10_000).collect();
        for min_chunk in [1, 7, 512, 4_999, 5_000, 10_000, 20_000] {
            let sums = map_chunks(&items, min_chunk, |first, chunk| {
                assert_eq!(chunk[0], first);
                chunk.to_vec()
            });
            assert_eq!(sums.concat(), items, "chunks of {min_chunk}");
            let mut taken = items.clone();
            let moved = map_chunks_mut(&mut taken, min_chunk, |first, chunk| {
                assert_eq!(chunk[0], first);
                chunk.iter_mut().map(std::mem::take).collect::<Vec<_>>()
            });
            assert_eq!(moved.concat(), items, "chunks of {min_chunk}");
            assert!(taken.iter().all(|&i| i == 0));
        }
        assert_eq!(map_chunks(&[0u8; 0], 4, |_, c| c.len()), [0]);
    }
}
