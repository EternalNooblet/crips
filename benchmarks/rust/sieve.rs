const LIMIT: usize = 10_000_000;

fn main() {
    let mut sieve = vec![1u8; LIMIT + 1];
    sieve[0] = 0;
    sieve[1] = 0;
    let mut i = 2usize;
    while i * i <= LIMIT {
        if sieve[i] == 1 {
            let mut j = i * i;
            while j <= LIMIT {
                sieve[j] = 0;
                j += i;
            }
        }
        i += 1;
    }
    let mut count = 0u64;
    let mut k = 0usize;
    while k <= LIMIT {
        if sieve[k] == 1 {
            count += 1;
        }
        k += 1;
    }
    println!("{}", count);
}
