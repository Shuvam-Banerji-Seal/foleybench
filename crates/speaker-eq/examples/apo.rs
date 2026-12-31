//! Shows what is read from files of Equalizer APO.
fn main() {
    for f in std::env::args().skip(1) {
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        match speaker_eq::model::parse_apo(&text) {
            Some((level, b)) => {
                let s = speaker_eq::model::Speaker { bands: b.clone(), ..Default::default() };
                println!("{f}: {} points, level in the file {level:.1} dB, room by itself {:.1} dB", b.len(), -s.headroom(0.0));
            }
            None => println!("{f}: nothing"),
        }
    }
}
