//! Work split over the machine's cores with scoped threads, for what a heavily typeset script
//! makes long: hundreds of thousands of lines of kilobytes each to parse, write or hash. A small
//! job runs where it is called, so an ordinary script never starts a thread.

/// The most threads one job is split over: past this the lines' allocations wait for each other
/// more than the threads gain.
const MAX_THREADS: usize = 8;

/// How many threads a job of `len` items gets when each is to have at least `min_chunk` of them.
fn threads(len: usize, min_chunk: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.min(MAX_THREADS).min(len / min_chunk.max(1)).max(1)
}

/// `f(index of the chunk's first item, chunk)` over consecutive chunks of `items`, each chunk on
/// a thread of its own when there are at least two of `min_chunk` items; the results in the
/// chunks' order. A panic in `f` is the caller's.
pub fn map_chunks<T: Sync, R: Send>(
    items: &[T],
    min_chunk: usize,
    f: impl Fn(usize, &[T]) -> R + Sync,
) -> Vec<R> {
    let n = threads(items.len(), min_chunk);
    if n < 2 {
        return vec![f(0, items)];
    }
    let size = items.len().div_ceil(n);
    std::thread::scope(|s| {
        let f = &f;
        let running: Vec<_> = items
            .chunks(size)
            .enumerate()
            .map(|(k, chunk)| s.spawn(move || f(k * size, chunk)))
            .collect();
        running.into_iter().map(joined).collect()
    })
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
    let size = items.len().div_ceil(n);
    std::thread::scope(|s| {
        let f = &f;
        let running: Vec<_> = items
            .chunks_mut(size)
            .enumerate()
            .map(|(k, chunk)| s.spawn(move || f(k * size, chunk)))
            .collect();
        running.into_iter().map(joined).collect()
    })
}

fn joined<R>(thread: std::thread::ScopedJoinHandle<'_, R>) -> R {
    thread
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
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
