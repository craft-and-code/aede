//! Own local cache seed, following the reviewed upstream index/text formats.
pub struct Transport;
impl aede_autoeq::Fetch for Transport {
    fn get(&mut self, url: &str, _limit: usize) -> Result<Vec<u8>, String> {
        Ok(if url.ends_with("INDEX.md") {
            b"- [Sennheiser HD 650](./oratory1990/over-ear/Sennheiser%20HD%20650) by oratory1990\n"
                .to_vec()
        } else {
            b"Preamp: -5 dB\nFilter 1: ON PK Fc 900 Hz Gain 3 dB Q 1.25".to_vec()
        })
    }
}
