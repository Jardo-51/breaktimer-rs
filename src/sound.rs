use std::io::Cursor;
use std::thread;

use rodio::{Decoder, DeviceSinkBuilder, Player};

use crate::settings::SoundType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    BreakStart,
    BreakEnd,
}

/// Plays a sound in the background.
pub fn play(sound: SoundType, moment: Moment, volume: f32) {
    let Some(data) = sound_data(sound, moment) else {
        return;
    };
    // The audio device is only kept open while it's needed.
    thread::spawn(move || {
        if let Err(error) = play_data(data, volume) {
            log::error!("Failed to play a sound: {error}");
        }
    });
}

fn play_data(data: &'static [u8], volume: f32) -> Result<(), Box<dyn std::error::Error>> {
    let mut sink = DeviceSinkBuilder::open_default_sink()?;
    sink.log_on_drop(false);
    let player = Player::connect_new(sink.mixer());
    player.set_volume(volume.clamp(0.0, 1.0));
    player.append(Decoder::new_wav(Cursor::new(data))?);
    player.sleep_until_end();
    Ok(())
}

fn sound_data(sound: SoundType, moment: Moment) -> Option<&'static [u8]> {
    macro_rules! sound {
        ($name:literal) => {
            match moment {
                Moment::BreakStart => {
                    include_bytes!(concat!("../assets/sounds/", $name, "_start.wav"))
                }
                Moment::BreakEnd => include_bytes!(concat!("../assets/sounds/", $name, "_end.wav")),
            }
        };
    }

    Some(match sound {
        SoundType::None => return None,
        SoundType::Gong => sound!("gong"),
        SoundType::Blip => sound!("blip"),
        SoundType::Bloop => sound!("bloop"),
        SoundType::Ping => sound!("ping"),
        SoundType::Scifi => sound!("scifi"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_sounds_can_be_decoded() {
        use SoundType::*;
        for sound in [Gong, Blip, Bloop, Ping, Scifi] {
            for moment in [Moment::BreakStart, Moment::BreakEnd] {
                let data = sound_data(sound, moment).unwrap();
                let decoder = Decoder::new_wav(Cursor::new(data)).unwrap();
                assert!(decoder.count() > 1000, "{sound:?} {moment:?}");
            }
        }
        assert!(sound_data(None, Moment::BreakStart).is_none());
    }
}
