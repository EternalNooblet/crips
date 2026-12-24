const BYTES: usize = 16_000_000;

fn main() {
    let mut buf = vec![0u8; BYTES];
    let mut state: u64 = 42;
    let mut i: usize = 0;
    while i < BYTES {
        state = (state * 1103515245 + 12345) & 2147483647;
        if state % 9 == 0 {
            buf[i] = 32;
        } else {
            buf[i] = (97 + state % 26) as u8;
        }
        i += 1;
    }
    let mut words: u64 = 0;
    let mut sum: u64 = 0;
    let mut in_word = false;
    i = 0;
    while i < BYTES {
        let byte = buf[i];
        sum += byte as u64;
        if byte == 32 {
            in_word = false;
        } else if !in_word {
            words += 1;
            in_word = true;
        }
        i += 1;
    }
    let check: u64 = words * 1000003 + sum;
    println!("{}", check);
}
