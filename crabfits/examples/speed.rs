//! How long it takes to read the first image of a file: `speed FILE [THREADS]`. Best of ten, in milliseconds,
//! with a vector that is used again and with a new one each time.
use std::time::Instant;

fn best(mut work: impl FnMut()) -> f64 {
    let once = |_| {
        let t = Instant::now();
        work();
        t.elapsed().as_secs_f64() * 1e3
    };
    (0..10).map(once).fold(f64::INFINITY, f64::min)
}

fn main() -> crabfits::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let mut fits = crabfits::open(&args[1])?;
    if let Some(n) = args.get(2) {
        fits = fits.threads(n.parse().unwrap());
    }
    let image = fits.first_image()?;
    let mut pixels = vec![0f32; image.shape().iter().product()];
    let again = best(|| image.read_into(&mut pixels).unwrap());
    let new = best(|| drop(image.read::<f32>().unwrap()));
    println!("{again:.1} {new:.1}  {:?} {:?}", image.kind(), image.shape());
    Ok(())
}
