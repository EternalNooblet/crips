const N: u64 = 512;

fn main() {
    let n = N as usize;
    let mut a = vec![0i64; n * n];
    let mut b = vec![0i64; n * n];
    let mut c = vec![0i64; n * n];
    let mut state: u64 = 12345;
    let mut i: usize = 0;
    while i < n * n {
        state = (state * 1103515245 + 12345) & 2147483647;
        a[i] = (state % 100) as i64;
        state = (state * 1103515245 + 12345) & 2147483647;
        b[i] = (state % 100) as i64;
        i += 1;
    }
    let mut row: usize = 0;
    while row < n {
        let mut k: usize = 0;
        while k < n {
            let aik = a[row * n + k];
            let mut j: usize = 0;
            while j < n {
                c[row * n + j] += aik * b[k * n + j];
                j += 1;
            }
            k += 1;
        }
        row += 1;
    }
    let mut sum: i64 = 0;
    let mut idx: usize = 0;
    while idx < n * n {
        sum += c[idx];
        idx += 1;
    }
    println!("{}", sum);
}
