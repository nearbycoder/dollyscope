use media::decode::VideoDecoder;
fn main() {
    let p = std::env::args().nth(1).unwrap();
    let mut d = VideoDecoder::open(std::path::Path::new(&p)).unwrap();
    println!("{:?} hw={}", d.info(), d.is_hardware());
    let mut n = 0;
    while let Some(f) = d.next_frame().unwrap() {
        if !(3..=57).contains(&n) {
            println!("next {n} pts {:.4}", f.pts);
        }
        n += 1;
    }
    println!("count {n} hw={}", d.is_hardware());
    for t in [0.9, 0.5, 1.5] {
        let f = d.frame_at(t).unwrap().unwrap();
        println!("frame_at {t} -> pts {:.4}", f.pts);
    }
}
