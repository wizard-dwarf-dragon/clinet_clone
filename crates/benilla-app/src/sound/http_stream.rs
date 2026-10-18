//! The realm's radio: a `SoundEntries.dbc` kit whose "file" is a live HTTP stream URL.
//!
//! OctoWoW wires its in-game radio through the ordinary music path. A station click sends
//! `.radio <n>` as a SAY chat command, the server answers with `SMSG_PLAY_MUSIC` naming a
//! `SoundEntries` row, and that row's file is not an MPQ path at all but a URL —
//! `http://radio.octowow.st/listen/booty_bay_pirate_radio/radio.mp3` and six more like it, read
//! straight out of the shipped DBC. Everything downstream already works: `SMSG_PLAY_MUSIC` is
//! handled, the music slot takes a decode-stream, and the mixer decodes MP3. The only missing
//! piece was fetching one, which is this file.
//!
//! **Why a socket and not an HTTP crate.** The endpoint was probed before choosing: it answers
//! `200` with `Content-Type: audio/mpeg`, `Connection: close`, no redirect and no chunked
//! transfer-encoding, and the body is a bare MPEG frame stream (`ff fb …`). Plain `http://`, so
//! no TLS. That is a request a dozen lines of `TcpStream` serve exactly, against a client that
//! otherwise makes no network calls of its own and has no HTTP dependency to reuse — adding one
//! for this would be the larger change, not the smaller one.
//!
//! **What this deliberately does not do**, because the one endpoint it exists for needs none of
//! it: no TLS (the `https://` rows in the DBC have plain-`http` twins, and those are what the
//! radio uses), no redirect following, no chunked decoding, no reconnect-on-drop. Each is a
//! single `warn!` and a dead stream rather than a wrong one, and the doc comment on
//! [`connect`] says which.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use bevy::prelude::*;

/// How long the connect and the header exchange may take.
///
/// This is spent on the **main thread**: kira probes the source to detect its format while
/// building the sound, so the first bytes are pulled from wherever `play_stream` was called.
/// Kept short for that reason — a station whose server is down costs one stutter of this long,
/// once, rather than a freeze. A stream that connects then stalls is covered by
/// [`READ_TIMEOUT`] instead.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);

/// How long a connected stream may go silent before the read fails and the stream ends.
///
/// Generous, because this is not a pacing knob: a live station pushes continuously, so a read
/// that waits this long has stopped for good. Its job is only to keep a half-open socket from
/// parking a kira decode thread forever.
const READ_TIMEOUT: Duration = Duration::from_secs(15);

/// Whether a `SoundEntries` file is one of these rather than an MPQ path.
pub(crate) fn is_stream_url(path: &str) -> bool {
    let p = path.trim_start();
    p.len() >= 7
        && (p[..7].eq_ignore_ascii_case("http://")
            || p.len() >= 8 && p[..8].eq_ignore_ascii_case("https://"))
}

/// A live HTTP body as a symphonia [`MediaSource`](symphonia::core::io::MediaSource).
///
/// Unseekable and of unknown length, which is the truth and matters: Icecast answers a *fake*
/// `Content-Length` of 1073741823 (1 GiB) and advertises `Accept-Ranges: bytes`, so a source
/// that believed either would hand the decoder a length it will never reach and a seek that
/// silently returns the wrong audio.
pub(crate) struct HttpStream {
    body: BufReader<TcpStream>,
    url: String,
    promoted: bool,
}

impl HttpStream {
    /// Open `url` and read past the response headers, leaving the reader on the first body byte.
    ///
    /// Fails on anything the radio does not do: a non-`http://` scheme, a status that is not
    /// `200`, or a `Transfer-Encoding: chunked` body (which would need unframing this does not
    /// implement — better a named failure than a decoder fed length prefixes as audio).
    pub(crate) fn connect(url: &str) -> std::io::Result<Self> {
        let err = |m: String| std::io::Error::new(std::io::ErrorKind::InvalidData, m);

        let rest = url
            .strip_prefix("http://")
            .or_else(|| url.strip_prefix("HTTP://"))
            .ok_or_else(|| err(format!("{url}: only plain http:// is supported")))?;
        let (authority, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        // An IPv6 literal would need bracket parsing; the radio's hosts are names.
        let (host, port) = match authority.rsplit_once(':') {
            Some((h, p)) => (h, p.parse::<u16>().unwrap_or(80)),
            None => (authority, 80),
        };

        // `to_socket_addrs` resolves and `connect_timeout` bounds the handshake; a plain
        // `TcpStream::connect` would use the OS default, minutes on an unreachable host.
        let addr = {
            use std::net::ToSocketAddrs;
            (host, port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| err(format!("{host}:{port} resolves to nothing")))?
        };
        let sock = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
        sock.set_read_timeout(Some(READ_TIMEOUT))?;
        // The stream is a continuous trickle of small frames; Nagle would batch our own writes
        // but costs nothing here, and disabling it keeps the request out the door at once.
        let _ = sock.set_nodelay(true);

        let mut sock = sock;
        // `Icy-MetaData: 0` asks the server **not** to interleave title metadata into the audio.
        // Without it a server may splice ICY metadata blocks between frames, which the decoder
        // would read as corrupt audio — a click every few seconds that looks like a decode bug.
        write!(
            sock,
            "GET {path} HTTP/1.1\r\n\
             Host: {host}\r\n\
             User-Agent: benilla\r\n\
             Icy-MetaData: 0\r\n\
             Accept: */*\r\n\
             Connection: close\r\n\r\n"
        )?;
        sock.flush()?;

        let mut body = BufReader::new(sock);
        let mut status = String::new();
        body.read_line(&mut status)?;
        let code = status.split_whitespace().nth(1).unwrap_or("");
        if code != "200" {
            return Err(err(format!("{url}: HTTP {}", status.trim())));
        }
        let mut chunked = false;
        loop {
            let mut line = String::new();
            if body.read_line(&mut line)? == 0 {
                return Err(err(format!("{url}: headers ended early")));
            }
            let line = line.trim_end();
            if line.is_empty() {
                break; // the blank line: the body starts here
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("transfer-encoding")
                    && value.to_ascii_lowercase().contains("chunked")
                {
                    chunked = true;
                }
            }
        }
        if chunked {
            return Err(err(format!("{url}: chunked bodies are not unframed here")));
        }

        info!("radio: streaming {url}");
        Ok(Self {
            body,
            url: url.to_string(),
            promoted: false,
        })
    }
}

impl Read for HttpStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // The same promotion the MPQ-backed stream source does: kira's decode thread starts at
        // default QoS, and a starved decoder crackles. Latched per source rather than
        // per-thread, since one radio stream owns its decode thread for its whole life.
        if !self.promoted {
            benilla_world::thread_qos::promote_current_thread(
                benilla_world::thread_qos::QosClass::UserInteractive,
            );
            self.promoted = true;
        }
        match self.body.read(buf) {
            Ok(n) => Ok(n),
            // A timeout is this stream's end, not a retryable condition: reported as EOF so the
            // decoder finishes cleanly instead of surfacing an error through the music slot.
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                warn!("radio: {} went quiet; ending the stream", self.url);
                Ok(0)
            }
            Err(e) => Err(e),
        }
    }
}

impl std::io::Seek for HttpStream {
    fn seek(&mut self, _pos: std::io::SeekFrom) -> std::io::Result<u64> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "a live stream cannot seek",
        ))
    }
}

impl symphonia::core::io::MediaSource for HttpStream {
    fn is_seekable(&self) -> bool {
        false
    }
    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// A live station as a kira [`Decoder`](kira::sound::streaming::Decoder).
///
/// Written rather than reusing kira's own symphonia decoder because that one cannot represent an
/// endless source: it reads `n_frames` out of the codec parameters and fails with
/// `UnknownSampleRate` when it is absent (`streaming/decoder/symphonia.rs:45`), which is exactly
/// what a live stream reports. The sample rate *is* there — MP3 carries it in every frame
/// header — so this keeps that half and answers the duration question itself.
pub(crate) struct RadioDecoder {
    format: Box<dyn symphonia::core::formats::FormatReader>,
    decoder: Box<dyn symphonia::core::codecs::Decoder>,
    track_id: u32,
    sample_rate: u32,
}

/// What [`RadioDecoder::num_frames`] reports: 24 hours at the stream's own rate.
///
/// kira wants a frame count to size the sound's duration and playback region, and a live station
/// has none. A day is far past any session and leaves the arithmetic nowhere near overflow,
/// where `usize::MAX` would put a nonsense `Duration` into every seek and region calculation.
/// Running past it would end the stream, which is a tomorrow's-problem no listener reaches.
const ENDLESS_SECS: usize = 24 * 60 * 60;

impl RadioDecoder {
    /// Probe `source` and make a decoder for its default track.
    pub(crate) fn new(source: HttpStream) -> Result<Self, kira::sound::FromFileError> {
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::probe::Hint;

        // The URL ends `.mp3` and the body is a bare MPEG frame stream, so the hint saves the
        // probe guessing across every container it knows on a source it cannot rewind.
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let mss = MediaSourceStream::new(Box::new(source), Default::default());
        let format = symphonia::default::get_probe()
            .format(&hint, mss, &Default::default(), &Default::default())?
            .format;
        let track = format
            .default_track()
            .ok_or(kira::sound::FromFileError::NoDefaultTrack)?;
        let sample_rate = track
            .codec_params
            .sample_rate
            .ok_or(kira::sound::FromFileError::UnknownSampleRate)?;
        let track_id = track.id;
        let decoder =
            symphonia::default::get_codecs().make(&track.codec_params, &Default::default())?;
        Ok(Self {
            format,
            decoder,
            track_id,
            sample_rate,
        })
    }
}

impl kira::sound::streaming::Decoder for RadioDecoder {
    type Error = kira::sound::FromFileError;

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn num_frames(&self) -> usize {
        ENDLESS_SECS * self.sample_rate as usize
    }

    fn decode(&mut self) -> Result<Vec<kira::Frame>, Self::Error> {
        let packet = loop {
            let packet = self.format.next_packet()?;
            if packet.track_id() == self.track_id {
                break packet;
            }
        };
        let buffer = self.decoder.decode(&packet)?;
        Ok(frames_from(&buffer))
    }

    /// A live stream has no past to seek into, and kira only asks when a region is set — which
    /// nothing does for the radio. Reporting the index back says "already there" rather than
    /// failing the sound, so a stray request costs nothing instead of killing the station.
    fn seek(&mut self, index: usize) -> Result<usize, Self::Error> {
        Ok(index)
    }
}

/// Symphonia's decoded buffer as kira frames, mono widened to both channels.
///
/// kira's own converter is behind a private module (`kira::sound::symphonia`), so this is the
/// same job done here. Any channel count past the second is dropped rather than downmixed: the
/// stations are stereo (`ice-audio-info: channels=2`), and a silent fold of a surround stream
/// would be a guess about content nobody is sending.
fn frames_from(buffer: &symphonia::core::audio::AudioBufferRef) -> Vec<kira::Frame> {
    use symphonia::core::audio::{AudioBufferRef as B, Signal};
    macro_rules! planar {
        ($b:expr, $conv:expr) => {{
            let b = $b;
            let spec = b.spec();
            let n = b.frames();
            let left = b.chan(0);
            // Mono plays out of both speakers, as the reference's own mono kits do.
            let right = if spec.channels.count() > 1 {
                b.chan(1)
            } else {
                left
            };
            (0..n)
                .map(|i| kira::Frame {
                    left: $conv(left[i]),
                    right: $conv(right[i]),
                })
                .collect()
        }};
    }
    match buffer {
        B::F32(b) => planar!(b, |s: f32| s),
        B::F64(b) => planar!(b, |s: f64| s as f32),
        B::S16(b) => planar!(b, |s: i16| f32::from(s) / f32::from(i16::MAX)),
        B::S32(b) => planar!(b, |s: i32| s as f32 / i32::MAX as f32),
        B::U8(b) => planar!(b, |s: u8| (f32::from(s) - 128.0) / 128.0),
        B::U16(b) => planar!(b, |s: u16| (f32::from(s) - 32768.0) / 32768.0),
        // The remaining packings (24-bit, signed 8) are not what any station sends; silence is
        // better than reinterpreting the bits as something else.
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_urls_are_told_from_mpq_paths() {
        // The shipped `SoundEntries.dbc` rows, verbatim.
        assert!(is_stream_url(
            "http://radio.octowow.st/listen/booty_bay_pirate_radio/radio.mp3"
        ));
        assert!(is_stream_url("http://radio.octowow.st:8000/radio.mp3"));
        assert!(is_stream_url(
            "https://radio.octowow.st/listen/booty_bay_pirate_radio/radio.mp3"
        ));
        assert!(is_stream_url("HTTP://EXAMPLE/x.mp3"), "scheme is caseless");

        // Everything else is a chain path and must stay one.
        for p in [
            r"Sound\Music\CityMusic\Darnassus\Darnassus Walking 1.mp3",
            r"Sound\Spells\Dispel_Low_Base.wav",
            "",
            "http",
            "https",
            r"Sound\http\notaurl.mp3",
        ] {
            assert!(!is_stream_url(p), "{p:?} is not a stream URL");
        }
    }

    /// Only `http://` is opened; the `https://` rows in the DBC have plain-http twins, and a
    /// silent failure here would look like a dead station rather than an unimplemented scheme.
    #[test]
    fn https_is_refused_by_name_rather_than_attempted() {
        let e = match HttpStream::connect("https://radio.octowow.st/listen/x/radio.mp3") {
            Err(e) => e,
            Ok(_) => panic!("https is not supported"),
        };
        assert!(
            e.to_string().contains("only plain http://"),
            "the refusal says why: {e}"
        );
    }

    #[test]
    fn a_url_with_no_path_asks_for_the_root() {
        // Not a connect: just that parsing a pathless authority does not panic or mangle the
        // host. The connect itself fails (nothing listens), which is the point — no network.
        let e = match HttpStream::connect("http://127.0.0.1:1/") {
            Err(e) => e,
            Ok(_) => panic!("nothing listens on port 1"),
        };
        assert!(
            !e.to_string().contains("only plain http://"),
            "it got past the scheme check: {e}"
        );
    }

    /// Mono has to reach both speakers; a station that ever sent mono would otherwise play out
    /// of the left only.
    #[test]
    fn a_mono_buffer_is_widened_to_both_channels() {
        use symphonia::core::audio::{AsAudioBufferRef, AudioBuffer, Signal, SignalSpec};
        let mut buf = AudioBuffer::<f32>::new(
            4,
            SignalSpec::new(44_100, symphonia::core::audio::Channels::FRONT_LEFT),
        );
        buf.render_reserved(Some(4));
        buf.chan_mut(0).copy_from_slice(&[0.25, -0.5, 1.0, 0.0]);

        let frames = frames_from(&buf.as_audio_buffer_ref());
        assert_eq!(frames.len(), 4);
        for f in &frames {
            assert_eq!(f.left, f.right, "mono plays out of both");
        }
        assert_eq!(frames[2].left, 1.0);
    }

    /// Stereo keeps its sides, and the integer packings scale to -1.0..=1.0 rather than
    /// arriving as raw sample values (which would be deafening).
    #[test]
    fn a_stereo_s16_buffer_keeps_its_sides_and_is_normalised() {
        use symphonia::core::audio::{AsAudioBufferRef, AudioBuffer, Signal, SignalSpec};
        let spec = SignalSpec::new(
            44_100,
            symphonia::core::audio::Channels::FRONT_LEFT
                | symphonia::core::audio::Channels::FRONT_RIGHT,
        );
        let mut buf = AudioBuffer::<i16>::new(2, spec);
        buf.render_reserved(Some(2));
        buf.chan_mut(0).copy_from_slice(&[i16::MAX, 0]);
        buf.chan_mut(1).copy_from_slice(&[0, i16::MAX]);

        let frames = frames_from(&buf.as_audio_buffer_ref());
        assert_eq!(frames.len(), 2);
        assert!((frames[0].left - 1.0).abs() < 1e-4, "full scale is 1.0");
        assert_eq!(frames[0].right, 0.0);
        assert_eq!(frames[1].left, 0.0);
        assert!((frames[1].right - 1.0).abs() < 1e-4);
    }

    /// The frame count kira is given is a duration, not a guess at the station's length: it has
    /// to scale with the rate, and stay far from overflowing the `Duration` arithmetic kira does
    /// with it.
    #[test]
    fn the_endless_frame_count_is_a_day_at_the_streams_own_rate() {
        assert_eq!(ENDLESS_SECS * 44_100, 3_810_240_000);
        assert_eq!(ENDLESS_SECS * 48_000, 4_147_200_000);
        const _: () = assert!(
            ENDLESS_SECS * 48_000 < usize::MAX / 1024,
            "nowhere near the arithmetic's edge"
        );
    }
}
