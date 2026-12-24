const W: u64 = 1600;
const H: u64 = 1200;
const MAX_ITER: u64 = 100;

fn main() {
    let mut total: u64 = 0;
    let mut y: u64 = 0;
    while y < H {
        let ci: f64 = y as f64 * 2.0 / H as f64 - 1.0;
        let mut x: u64 = 0;
        while x < W {
            let cr: f64 = x as f64 * 3.0 / W as f64 - 2.0;
            let mut zr: f64 = 0.0;
            let mut zi: f64 = 0.0;
            let mut iter: u64 = 0;
            while iter < MAX_ITER {
                let zr2: f64 = zr * zr;
                let zi2: f64 = zi * zi;
                if zr2 + zi2 > 4.0 {
                    break;
                }
                zi = 2.0 * zr * zi + ci;
                zr = zr2 - zi2 + cr;
                iter += 1;
            }
            total += iter;
            x += 1;
        }
        y += 1;
    }
    println!("{}", total);
}
