use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::Receiver;

#[test]
fn every_known_service_suggests_a_model_for_each_kind_it_makes() {
    for k in KNOWN {
        for kind in k.kinds() {
            assert!(!k.suggested(kind).is_empty(), "{} suggests no model for {}", k.name, kind.label());
        }
    }
}

/// A server that answers each request with the next of `replies` (status, content type, body, where `{base}`
/// becomes its own address) and hands back what it was sent: the request line, its headers and its body.
fn serve(replies: Vec<(u16, &'static str, Vec<u8>)>) -> (String, Receiver<(String, Vec<u8>)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = std::sync::mpsc::channel();
    let own = base.clone();
    std::thread::spawn(move || {
        for (status, kind, body) in replies {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut head = String::new();
            let mut length = 0usize;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line.to_ascii_lowercase().starts_with("content-length:") {
                    length = line[15..].trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                head.push_str(&line);
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            tx.send((head, sent)).unwrap();
            let body = if kind.contains("json") {
                String::from_utf8(body).unwrap().replace("{base}", &own).into_bytes()
            } else {
                body
            };
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    (base, rx)
}

fn ok(v: Value) -> (u16, &'static str, Vec<u8>) {
    (200, "application/json", v.to_string().into_bytes())
}

fn using(protocol: Protocol, base: &str, model: &str) -> Use {
    Use {
        endpoint: Endpoint { protocol, name: "Svc".into(), base: base.into(), key: "k-123".into(), extra: vec![] },
        model: model.into(),
        voice: String::new(),
    }
}

fn second() -> Vec<f32> {
    (0..HEARING_RATE).map(|i| (i as f32 * 0.05).sin() * 0.2).collect()
}

fn png(dir: &Path) -> std::path::PathBuf {
    let p = dir.join("still.png");
    std::fs::write(&p, b"\x89PNG\r\n\x1a\nfake").unwrap();
    p
}

fn no() -> AtomicBool {
    AtomicBool::new(false)
}

#[test]
fn openai_hears_words_and_newer_models_answer_text() {
    let reply = json!({"text": "Hello there", "words": [{"word": "Hello", "start": 0.1, "end": 0.4}, {"word": "there", "start": 0.5, "end": 0.9}]});
    let (base, sent) = serve(vec![ok(reply), ok(json!({"text": "Hello  there"}))]);
    let words =
        transcribe(&using(Protocol::OpenAi, &format!("{base}/v1"), "whisper-1"), &second(), 2_000_000, Some("en"))
            .unwrap();
    assert_eq!(
        words,
        vec![
            Word { start_us: 2_100_000, end_us: 2_400_000, text: "Hello".into() },
            Word { start_us: 2_500_000, end_us: 2_900_000, text: "there".into() }
        ]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/audio/transcriptions") && head.contains("Bearer k-123"), "{head}");
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("whisper-1") && body.contains("timestamp_granularities[]") && body.contains("RIFF"));

    let words =
        transcribe(&using(Protocol::OpenAi, &format!("{base}/v1"), "gpt-4o-transcribe"), &second(), 0, None).unwrap();
    assert_eq!(words, vec![Word { start_us: 0, end_us: 1_000_000, text: "Hello there".into() }]);
    let (_, body) = sent.recv().unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("gpt-4o-transcribe") && !body.contains("timestamp_granularities"));
}

#[test]
fn deepgram_elevenlabs_and_cohere_hear() {
    let deepgram = json!({"results": {"channels": [{"alternatives": [{"words": [{"word": "hi", "punctuated_word": "Hi.", "start": 1.0, "end": 1.25}]}]}]}});
    let eleven = json!({"words": [{"text": "Yes", "start": 0.0, "end": 0.3, "type": "word"}, {"text": " ", "start": 0.3, "end": 0.4, "type": "spacing"}, {"text": "(laughs)", "start": 0.4, "end": 0.9, "type": "audio_event"}]});
    let (base, sent) = serve(vec![ok(deepgram), ok(eleven), ok(json!({"text": "Bonjour à tous"}))]);
    let words = transcribe(&using(Protocol::Deepgram, &base, "nova-2"), &second(), 0, None).unwrap();
    assert_eq!(words, vec![Word { start_us: 1_000_000, end_us: 1_250_000, text: "Hi.".into() }]);
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/listen?model=nova-2&smart_format=true&detect_language=true"), "{head}");
    assert!(head.contains("Token k-123") && head.to_ascii_lowercase().contains("content-type: audio/wav"));
    assert_eq!(&body[..4], b"RIFF");

    let words = transcribe(&using(Protocol::ElevenLabs, &base, ""), &second(), 500_000, Some("en")).unwrap();
    assert_eq!(words, vec![Word { start_us: 500_000, end_us: 800_000, text: "Yes".into() }]);
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/speech-to-text") && head.contains("xi-api-key: k-123"), "{head}");
    assert!(String::from_utf8_lossy(&body).contains("scribe_v2"));

    let words =
        transcribe(&using(Protocol::Cohere, &base, "cohere-transcribe-2.0"), &second(), 3_000_000, Some("fr")).unwrap();
    assert_eq!(words, vec![Word { start_us: 3_000_000, end_us: 4_000_000, text: "Bonjour à tous".into() }]);
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v2/audio/transcriptions") && head.contains("Bearer k-123"), "{head}");
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("cohere-transcribe-2.0") && body.contains("name=\"language\"\r\n\r\nfr"));
}

#[test]
fn openai_and_elevenlabs_speak() {
    let pcm = vec![0u8; 24_000];
    let (base, sent) =
        serve(vec![(200, "application/octet-stream", pcm.clone()), (200, "application/octet-stream", pcm)]);
    let mut u = using(Protocol::OpenAi, &format!("{base}/v1"), "tts-1");
    u.voice = "nova".into();
    assert_eq!(speak(&u, "Hello.", 1.0).unwrap().len(), 12_000);
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/audio/speech"), "{head}");
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        (body["voice"].as_str(), body["model"].as_str(), body["response_format"].as_str()),
        (Some("nova"), Some("tts-1"), Some("pcm"))
    );

    let mut u = using(Protocol::ElevenLabs, &base, "eleven_v3");
    u.voice = "v-1".into();
    speak(&u, "Hi.", 1.0).unwrap();
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/text-to-speech/v-1?output_format=pcm_24000"), "{head}");
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["model_id"], "eleven_v3");
    assert_eq!(
        speak(&using(Protocol::Fal, &base, "x"), "Hi", 1.0).unwrap_err(),
        "Svc (fal API) doesn't do text to speech here"
    );
}

#[test]
fn a_service_error_reads_as_its_message() {
    let (base, _sent) =
        serve(vec![(401, "application/json", br#"{"error":{"message":"Incorrect API key provided"}}"#.to_vec())]);
    let e = speak(&using(Protocol::OpenAi, &base, ""), "Hi.", 1.0).unwrap_err();
    assert_eq!(e, "Svc answered 401: Incorrect API key provided. Check its API key in Settings > Providers.");
}

#[test]
fn openai_makes_and_edits_pictures() {
    let dir = tempfile::tempdir().unwrap();
    let (base, sent) = serve(vec![
        ok(json!({"data": [{"b64_json": b64(b"picture")}]})),
        ok(json!({"data": [{"url": "{base}/files/out.webp"}]})),
        (200, "image/webp", b"edited".to_vec()),
    ]);
    let u = using(Protocol::OpenAi, &base, "gpt-image-1");
    let ask = Ask { prompt: "A red kite".into(), aspect: Some("16:9".into()), ..Ask::default() };
    assert_eq!(
        generate(&u, Kind::TextToImage, &ask, &no()).unwrap(),
        vec![Made { bytes: b"picture".to_vec(), ext: "png".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /images/generations"), "{head}");
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((body["model"].as_str(), body["size"].as_str()), (Some("gpt-image-1"), Some("1536x1024")));

    let ask = Ask { prompt: "Make it blue".into(), image: Some(png(dir.path())), ..Ask::default() };
    assert_eq!(
        generate(&u, Kind::ImageToImage, &ask, &no()).unwrap(),
        vec![Made { bytes: b"edited".to_vec(), ext: "webp".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /images/edits"), "{head}");
    let body = String::from_utf8_lossy(&body);
    assert!(body.contains("name=\"image\"; filename=\"still.png\"") && body.contains("Make it blue"));
    let (head, _) = sent.recv().unwrap();
    assert!(head.starts_with("GET /files/out.webp") && !head.contains("k-123"), "{head}");
}

#[test]
fn openai_video_waits_for_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let (base, sent) = serve(vec![
        ok(json!({"id": "vid_1", "status": "queued"})),
        ok(json!({"id": "vid_1", "status": "in_progress"})),
        ok(json!({"id": "vid_1", "status": "completed"})),
        (200, "video/mp4", b"movie".to_vec()),
    ]);
    let u = using(Protocol::OpenAi, &base, "some-video-model");
    let ask = Ask {
        prompt: "Waves".into(),
        image: Some(png(dir.path())),
        seconds: Some(8.0),
        aspect: Some("16:9".into()),
        ..Ask::default()
    };
    assert_eq!(
        generate(&u, Kind::ImageToVideo, &ask, &no()).unwrap(),
        vec![Made { bytes: b"movie".to_vec(), ext: "mp4".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /videos"), "{head}");
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((body["seconds"].as_str(), body["size"].as_str()), (Some("8"), Some("1280x720")));
    assert!(body["input_reference"]["image_url"].as_str().unwrap().starts_with("data:image/png;base64,"));
    assert!(sent.recv().unwrap().0.starts_with("GET /videos/vid_1 "));
    sent.recv().unwrap();
    let (head, _) = sent.recv().unwrap();
    assert!(head.starts_with("GET /videos/vid_1/content") && head.contains("Bearer k-123"), "{head}");
}

#[test]
fn gemini_makes_pictures_and_video() {
    let dir = tempfile::tempdir().unwrap();
    let (base, sent) = serve(vec![
        ok(
            json!({"candidates": [{"content": {"parts": [{"text": "Here"}, {"inlineData": {"mimeType": "image/jpeg", "data": b64(b"jpeg")}}]}}]}),
        ),
        ok(json!({"predictions": [{"bytesBase64Encoded": b64(b"png"), "mimeType": "image/png"}]})),
        ok(json!({"name": "models/veo/operations/op1"})),
        ok(json!({"name": "models/veo/operations/op1", "done": false})),
        ok(
            json!({"done": true, "response": {"generateVideoResponse": {"generatedSamples": [{"video": {"uri": "{base}/files/v1:download?alt=media"}}]}}}),
        ),
        (200, "video/mp4", b"veo".to_vec()),
    ]);
    let u = using(Protocol::Gemini, &base, "gemini-2.5-flash-image");
    let ask = Ask { prompt: "A cat".into(), image: Some(png(dir.path())), ..Ask::default() };
    assert_eq!(
        generate(&u, Kind::ImageToImage, &ask, &no()).unwrap(),
        vec![Made { bytes: b"jpeg".to_vec(), ext: "jpg".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(
        head.starts_with("POST /models/gemini-2.5-flash-image:generateContent")
            && head.contains("x-goog-api-key: k-123"),
        "{head}"
    );
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["contents"][0]["parts"][1]["inline_data"]["mime_type"], "image/png");

    let u = using(Protocol::Gemini, &base, "imagen-4.0-generate-001");
    let ask = Ask { prompt: "A dog".into(), aspect: Some("1:1".into()), ..Ask::default() };
    assert_eq!(generate(&u, Kind::TextToImage, &ask, &no()).unwrap()[0].ext, "png");
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /models/imagen-4.0-generate-001:predict"), "{head}");
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["parameters"]["aspectRatio"], "1:1");

    let u = using(Protocol::Gemini, &base, "veo-3.0-generate-001");
    let ask = Ask { prompt: "Rain".into(), seconds: Some(8.0), ..Ask::default() };
    assert_eq!(
        generate(&u, Kind::TextToVideo, &ask, &no()).unwrap(),
        vec![Made { bytes: b"veo".to_vec(), ext: "mp4".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /models/veo-3.0-generate-001:predictLongRunning"), "{head}");
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["parameters"]["durationSeconds"], 8);
    assert!(sent.recv().unwrap().0.starts_with("GET /models/veo/operations/op1 "));
    sent.recv().unwrap();
    let (head, _) = sent.recv().unwrap();
    assert!(head.starts_with("GET /files/v1:download") && head.contains("x-goog-api-key: k-123"), "{head}");
}

#[test]
fn gemini_omni_makes_video_from_words_or_a_picture() {
    let dir = tempfile::tempdir().unwrap();
    let video = |data: &[u8]| {
        ok(json!({"id": "i1", "status": "completed", "steps": [
            {"type": "user_input"},
            {"type": "model_output", "content": [{"type": "video", "mime_type": "video/mp4", "data": b64(data)}]}]}))
    };
    let (base, sent) = serve(vec![
        video(b"rain"),
        video(b"cat"),
        (404, "application/json", br#"{"error": {"message": "models/veo-3.0-generate-001 is not found"}}"#.to_vec()),
    ]);
    let u = using(Protocol::Gemini, &base, "gemini-omni-1.1-flash");
    let ask = Ask { prompt: "Rain".into(), aspect: Some("9:16".into()), ..Ask::default() };
    assert_eq!(
        generate(&u, Kind::TextToVideo, &ask, &no()).unwrap(),
        vec![Made { bytes: b"rain".to_vec(), ext: "mp4".into() }]
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /interactions") && head.contains("x-goog-api-key: k-123"), "{head}");
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((body["model"].as_str(), body["input"].as_str()), (Some("gemini-omni-1.1-flash"), Some("Rain")));
    assert_eq!(body["response_format"], json!({"type": "video", "aspect_ratio": "9:16"}));

    let ask = Ask { prompt: "It walks".into(), image: Some(png(dir.path())), ..Ask::default() };
    assert_eq!(generate(&u, Kind::ImageToVideo, &ask, &no()).unwrap()[0].bytes, b"cat");
    let body: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    assert_eq!(
        (body["input"][0]["type"].as_str(), body["input"][0]["mime_type"].as_str()),
        (Some("image"), Some("image/png"))
    );
    assert_eq!(body["input"][1]["text"], "It walks");
    assert_eq!(body["generation_config"]["video_config"]["task"], "image_to_video");

    let u = using(Protocol::Gemini, &base, "veo-3.0-generate-001");
    let err = generate(&u, Kind::TextToVideo, &Ask { prompt: "Rain".into(), ..Ask::default() }, &no()).unwrap_err();
    assert!(err.contains("answered 404") && err.contains("Gemini Omni Flash"), "{err}");
}

#[test]
fn gemini_lists_each_model_once_with_its_details() {
    let list = gemini_list(&json!({"models": [
        {"name": "models/gemini-2.5-flash", "displayName": "Gemini 2.5 Flash", "inputTokenLimit": 1048576,
         "outputTokenLimit": 65536, "thinking": true, "supportedGenerationMethods": ["generateContent", "countTokens"]},
        {"name": "models/gemini-omni-1.1-flash", "displayName": "Gemini Omni 1.1 Flash", "supportedGenerationMethods": ["generateContent"]},
        {"name": "models/veo-3.0-generate-001", "supportedGenerationMethods": ["predictLongRunning"]},
        {"name": "models/gemini-nano-banana-2.1", "supportedGenerationMethods": ["generateContent"]},
        {"name": "models/gemini-embedding-001", "supportedGenerationMethods": ["embedContent"]},
        {"name": "models/gemini-2.5-flash", "supportedGenerationMethods": ["generateContent"]}]}));
    let ids: Vec<&str> = list.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-2.5-flash", "gemini-omni-1.1-flash", "veo-3.0-generate-001", "gemini-nano-banana-2.1"]);
    let flash = &list[0];
    assert!(flash.is_chat());
    assert_eq!(flash.name.as_deref(), Some("Gemini 2.5 Flash"));
    assert_eq!(
        (flash.context_window, flash.max_output_tokens, flash.reasoning),
        (Some(1048576), Some(65536), Some(true))
    );
    for m in &list[1..3] {
        assert_eq!(
            (m.input.as_deref(), m.output.as_deref()),
            (Some(&["text".to_string(), "image".to_string()][..]), Some("video"))
        );
    }
    assert_eq!(list[3].output.as_deref(), Some("image"));
}

#[test]
fn fal_queues_and_fetches_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let (base, sent) = serve(vec![
        ok(
            json!({"request_id": "r1", "status_url": "{base}/fal-ai/kling/requests/r1/status", "response_url": "{base}/fal-ai/kling/requests/r1"}),
        ),
        ok(json!({"status": "IN_PROGRESS"})),
        ok(json!({"status": "COMPLETED"})),
        ok(json!({"video": {"url": "{base}/media/out.mp4", "content_type": "video/mp4"}})),
        (200, "application/octet-stream", b"clip".to_vec()),
    ]);
    let mut options = Map::new();
    options.insert("negative_prompt".into(), json!("blur"));
    let ask =
        Ask { prompt: "A boat".into(), image: Some(png(dir.path())), seconds: Some(5.0), options, ..Ask::default() };
    let made =
        generate(&using(Protocol::Fal, &base, "fal-ai/kling/image-to-video"), Kind::ImageToVideo, &ask, &no()).unwrap();
    assert_eq!(made, vec![Made { bytes: b"clip".to_vec(), ext: "mp4".into() }]);
    let (head, body) = sent.recv().unwrap();
    assert!(
        head.starts_with("POST /fal-ai/kling/image-to-video") && head.contains("Authorization: Key k-123"),
        "{head}"
    );
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((body["duration"].as_str(), body["negative_prompt"].as_str()), (Some("5"), Some("blur")));
    assert!(body["image_url"].as_str().unwrap().starts_with("data:image/png"));
    assert!(sent.recv().unwrap().0.starts_with("GET /fal-ai/kling/requests/r1/status"));
}

#[test]
fn replicate_follows_the_prediction() {
    let (base, sent) = serve(vec![
        (
            201,
            "application/json",
            json!({"id": "p1", "status": "processing", "urls": {"get": "{base}/v1/predictions/p1"}})
                .to_string()
                .into_bytes(),
        ),
        ok(json!({"id": "p1", "status": "succeeded", "output": ["{base}/out/a.webp", "{base}/out/b.webp"]})),
        (200, "image/webp", b"a".to_vec()),
        (200, "image/webp", b"b".to_vec()),
    ]);
    let ask = Ask { prompt: "Two pears".into(), aspect: Some("1:1".into()), ..Ask::default() };
    let made = generate(
        &using(Protocol::Replicate, &format!("{base}/v1"), "black-forest-labs/flux-schnell"),
        Kind::TextToImage,
        &ask,
        &no(),
    )
    .unwrap();
    assert_eq!(made.len(), 2);
    let (head, body) = sent.recv().unwrap();
    assert!(
        head.starts_with("POST /v1/models/black-forest-labs/flux-schnell/predictions")
            && head.contains("Prefer: wait=60"),
        "{head}"
    );
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["input"]["aspect_ratio"], "1:1");
}

#[test]
fn runway_runs_a_task_and_a_failure_reads_as_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (base, sent) = serve(vec![
        ok(json!({"id": "t1"})),
        ok(json!({"status": "SUCCEEDED", "output": ["{base}/o/clip.mp4"]})),
        (200, "video/mp4", b"run".to_vec()),
        ok(json!({"id": "t2"})),
        ok(json!({"status": "FAILED", "failure": "The prompt was not allowed"})),
    ]);
    let u = using(Protocol::Runway, &base, "gen4_turbo");
    let ask = Ask {
        prompt: "Pan left".into(),
        image: Some(png(dir.path())),
        seconds: Some(5.0),
        aspect: Some("9:16".into()),
        ..Ask::default()
    };
    assert_eq!(generate(&u, Kind::ImageToVideo, &ask, &no()).unwrap()[0].bytes, b"run");
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /image_to_video") && head.contains("X-Runway-Version: 2024-11-06"), "{head}");
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!((body["ratio"].as_str(), body["duration"].as_i64()), (Some("720:1280"), Some(5)));
    let e = generate(&u, Kind::TextToVideo, &Ask { prompt: "x".into(), ..Ask::default() }, &no()).unwrap_err();
    assert_eq!(e, "Svc couldn't make it: The prompt was not allowed");
}

#[test]
fn elevenlabs_makes_sound() {
    let (base, sent) = serve(vec![(200, "audio/mpeg", b"ID3".to_vec())]);
    let ask = Ask { prompt: "Door creaks".into(), seconds: Some(3.0), ..Ask::default() };
    assert_eq!(
        generate(&using(Protocol::ElevenLabs, &base, "eleven_text_to_sound_v2"), Kind::TextToSound, &ask, &no())
            .unwrap()[0]
            .ext,
        "mp3"
    );
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /v1/sound-generation"), "{head}");
    assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["duration_seconds"], 3.0);
}

#[test]
fn what_cant_be_made_says_why_and_a_wait_can_be_stopped() {
    let u = using(Protocol::Deepgram, "http://127.0.0.1:9", "nova-3");
    assert_eq!(
        generate(&u, Kind::TextToImage, &Ask { prompt: "x".into(), ..Ask::default() }, &no()).unwrap_err(),
        "Svc (Deepgram API) doesn't do text to image here"
    );
    let u = using(Protocol::Fal, "http://127.0.0.1:9", "");
    assert!(generate(&u, Kind::TextToImage, &Ask { prompt: "x".into(), ..Ask::default() }, &no())
        .unwrap_err()
        .starts_with("no model is set"));
    assert!(generate(&u, Kind::ImageToVideo, &Ask::default(), &no()).unwrap_err().contains("needs a picture"));
    let stop = AtomicBool::new(true);
    assert_eq!(wait::<()>("Svc", &stop, || Ok(None)).unwrap_err(), "stopped");
}

#[test]
fn each_service_lists_its_models_with_what_they_do() {
    let does = |list: &[ModelInfo], id: &str| {
        let m = list.iter().find(|m| m.id == id).unwrap_or_else(|| panic!("{id} isn't listed"));
        (m.input.clone().unwrap_or_default().join("+"), m.output.clone().unwrap_or_default())
    };
    let (base, sent) = serve(vec![
        ok(json!({"data": [{"id": "gpt-5"}, {"id": "whisper-1"}, {"id": "gpt-image-1"}, {"id": "text-embedding-3"}]})),
        ok(json!({"models": [
            {"name": "models/veo-3.0-generate-001", "displayName": "Veo 3", "supportedGenerationMethods": ["predictLongRunning"]},
            {"name": "models/gemini-2.5-flash-image", "supportedGenerationMethods": ["generateContent"]},
            {"name": "models/gemini-2.5-pro", "supportedGenerationMethods": ["generateContent"]}]})),
        ok(
            json!([{"model_id": "eleven_v3", "name": "Eleven v3", "can_do_text_to_speech": true}, {"model_id": "eleven_sts", "can_do_text_to_speech": false}]),
        ),
        ok(
            json!({"stt": [{"name": "nova-3", "canonical_name": "nova-3"}], "tts": [{"name": "aura-2", "canonical_name": "aura-2-thalia-en"}]}),
        ),
        ok(json!({"models": [{"name": "command-a"}, {"name": "cohere-transcribe-03-2026"}]})),
        ok(json!({"organization": {}, "tier": {"models": {"gen4_turbo": {}, "gen4_image": {}, "upscale_v1": {}}}})),
    ]);
    let e = |p| Endpoint { protocol: p, name: "Svc".into(), base: base.clone(), key: "k".into(), extra: vec![] };
    let openai = list_models(&e(Protocol::OpenAi)).unwrap();
    assert_eq!(openai.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["whisper-1", "gpt-image-1"]);
    assert_eq!(does(&openai, "whisper-1"), ("audio".into(), "text".into()));
    assert_eq!(does(&openai, "gpt-image-1"), ("text+image".into(), "image".into()));
    let gemini = list_models(&e(Protocol::Gemini)).unwrap();
    assert_eq!(does(&gemini, "veo-3.0-generate-001"), ("text+image".into(), "video".into()));
    assert_eq!(gemini.iter().find(|m| m.id == "veo-3.0-generate-001").unwrap().name.as_deref(), Some("Veo 3"));
    assert!(!gemini.iter().any(|m| m.id == "gemini-2.5-pro"));
    let eleven = list_models(&e(Protocol::ElevenLabs)).unwrap();
    assert_eq!((eleven.len(), does(&eleven, "eleven_v3")), (1, ("text".into(), "speech".into())));
    assert_eq!(does(&list_models(&e(Protocol::Deepgram)).unwrap(), "nova-3"), ("audio".into(), "text".into()));
    let cohere = list_models(&e(Protocol::Cohere)).unwrap();
    assert_eq!(cohere.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["cohere-transcribe-03-2026"]);
    let runway = list_models(&e(Protocol::Runway)).unwrap();
    assert_eq!(does(&runway, "gen4_turbo"), ("image".into(), "video".into()));
    assert_eq!(does(&runway, "gen4_image"), ("text".into(), "image".into()));
    assert!(!runway.iter().any(|m| m.id == "upscale_v1"));
    let heads: Vec<String> = sent.try_iter().map(|(h, _)| h.lines().next().unwrap_or("").to_string()).collect();
    assert!(heads[2].starts_with("GET /v1/models ") && heads[5].starts_with("GET /organization "), "{heads:?}");
}

#[test]
fn fal_and_replicate_list_models_by_kind_and_fal_gives_prices() {
    let empty = || ok(json!({"models": [], "has_more": false}));
    let (base, sent) = serve(vec![
        ok(
            json!({"models": [{"endpoint_id": "fal-ai/flux/dev", "metadata": {"display_name": "FLUX.1 [dev]", "category": "text-to-image"}}], "next_cursor": "c2", "has_more": true}),
        ),
        ok(json!({"models": [{"endpoint_id": "fal-ai/flux/schnell"}], "next_cursor": null, "has_more": false})),
        empty(),
        ok(json!({"models": [{"endpoint_id": "fal-ai/kling/text-to-video"}], "has_more": false})),
        empty(),
        empty(),
        ok(
            json!({"prices": [{"endpoint_id": "fal-ai/flux/dev", "unit_price": 0.025, "unit": "image", "currency": "USD"}]}),
        ),
    ]);
    let fal = list_models(&Endpoint {
        protocol: Protocol::Fal,
        name: "fal".into(),
        base: base.clone(),
        key: "k".into(),
        extra: vec![],
    })
    .unwrap();
    let dev = fal.iter().find(|m| m.id == "fal-ai/flux/dev").unwrap();
    assert_eq!((dev.name.as_deref(), dev.output.as_deref()), (Some("FLUX.1 [dev]"), Some("image")));
    assert_eq!(dev.price, Some(catalog::UnitPrice { usd: 0.025, per: "image".into() }));
    assert_eq!(fal.iter().find(|m| m.id == "fal-ai/kling/text-to-video").unwrap().output.as_deref(), Some("video"));
    let heads: Vec<String> = sent.try_iter().map(|(h, _)| h.lines().next().unwrap_or("").to_string()).collect();
    assert!(heads[0].starts_with("GET /models?category=text-to-image&status=active&limit=100 "), "{heads:?}");
    assert!(heads[1].contains("&cursor=c2"), "{heads:?}");
    assert!(heads[6].starts_with("GET /models/pricing?endpoint_id=fal-ai/flux/dev&"), "{heads:?}");

    let group = |owner: &str, name: &str| ok(json!({"slug": "x", "models": [{"owner": owner, "name": name}]}));
    let (base, _rep) = serve(vec![
        group("black-forest-labs", "flux-dev"),
        group("bfl", "kontext"),
        group("google", "veo-3"),
        group("kwaivgi", "kling"),
        group("meta", "musicgen"),
    ]);
    let rep = list_models(&Endpoint {
        protocol: Protocol::Replicate,
        name: "r".into(),
        base,
        key: "k".into(),
        extra: vec![],
    })
    .unwrap();
    let out: Vec<(&str, &str)> = rep.iter().map(|m| (m.id.as_str(), m.output.as_deref().unwrap_or(""))).collect();
    assert_eq!(
        out,
        [
            ("black-forest-labs/flux-dev", "image"),
            ("bfl/kontext", "image"),
            ("google/veo-3", "video"),
            ("kwaivgi/kling", "video"),
            ("meta/musicgen", "sound")
        ]
    );
}

#[test]
fn every_known_service_makes_only_what_its_protocol_does() {
    for k in KNOWN {
        assert!(k.kinds().iter().all(|kind| k.protocol.kinds().contains(kind)), "{}", k.id);
        assert!(k.key_env.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'));
    }
    assert_eq!(ext_in_url("https://x/a/b.MP4?sig=1"), Some("mp4".into()));
    assert_eq!(runway_ratio(Some("1280x768"), false), "1280:768");
}

#[test]
fn gemini_watches_a_video_and_says_what_happens() {
    let (base, sent) = serve(vec![ok(
        json!({"candidates": [{"content": {"parts": [{"text": "0:00 A kite rises."}, {"text": " 0:04 It lands."}]}}]}),
    )]);
    let dir = tempfile::tempdir().unwrap();
    let clip = dir.path().join("clip.mp4");
    std::fs::write(&clip, b"tiny").unwrap();
    let u = using(Protocol::Gemini, &base, "gemini-2.5-flash");
    assert_eq!(describe(&u, &clip, "", &no()).unwrap(), "0:00 A kite rises. 0:04 It lands.");
    let (head, body) = sent.recv().unwrap();
    assert!(
        head.starts_with("POST /models/gemini-2.5-flash:generateContent") && head.contains("x-goog-api-key: k-123"),
        "{head}"
    );
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["contents"][0]["parts"][0]["inline_data"]["mime_type"], "video/mp4");
    assert!(body["contents"][0]["parts"][1]["text"].as_str().unwrap().starts_with("Describe what happens"));
    assert!(describe(&using(Protocol::OpenAi, &base, "x"), &clip, "", &no())
        .unwrap_err()
        .contains("doesn't do video to text"));
    assert!(describe(&u, &dir.path().join("a.txt"), "", &no()).unwrap_err().contains("isn't a video"));
    assert_eq!(
        gemini_upload_url("https://generativelanguage.googleapis.com/v1beta"),
        "https://generativelanguage.googleapis.com/upload/v1beta/files"
    );
    assert_eq!(
        gemini_upload_url("https://gw.example.com/google/v1beta/"),
        "https://gw.example.com/google/upload/v1beta/files"
    );
}

#[test]
fn long_text_is_said_in_pieces() {
    let text = "One two three. ".repeat(400);
    let p = pieces(&text, 4000);
    assert!(p.len() >= 2 && p.iter().all(|s| s.len() <= 4000 && s.ends_with('.')));
    assert_eq!(p.join(" ").split_whitespace().count(), text.split_whitespace().count());
}

#[test]
fn typed_fal_video_preserves_anchors_and_labelled_appearance_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    };
    let start_frame = file("start.png", b"start");
    let end_frame = file("end.png", b"end");
    let character = file("character.png", b"character");
    let environment = file("environment.jpg", b"environment");
    let (base, sent) = serve(vec![ok(json!({
        "request_id": "r1", "status_url": "{base}/status", "response_url": "{base}/result"
    }))]);
    let u = using(Protocol::Fal, &base, "fal-ai/kling-video/o3/4k/reference-to-video");
    let ask = Ask {
        prompt: "Walk into the courtyard".into(),
        seconds: Some(5.0),
        aspect: Some("16:9".into()),
        video_refs: Some(VideoReferences {
            start_frame: Some(start_frame),
            end_frame: Some(end_frame),
            reference_images: vec![
                ReferenceImage {
                    path: character,
                    role: ReferenceRole::Character,
                    label: "Mira".into(),
                    description: "Keep her red scarf".into(),
                },
                ReferenceImage {
                    path: environment,
                    role: ReferenceRole::Environment,
                    label: "Courtyard".into(),
                    description: "Keep the stone arch".into(),
                },
            ],
        }),
        ..Ask::default()
    };
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Job(_)));
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /fal-ai/kling-video/o3/4k/reference-to-video"));
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["start_image_url"], format!("data:image/png;base64,{}", b64(b"start")));
    assert_eq!(body["end_image_url"], format!("data:image/png;base64,{}", b64(b"end")));
    assert_eq!(
        body["image_urls"],
        json!([
            format!("data:image/png;base64,{}", b64(b"character")),
            format!("data:image/jpeg;base64,{}", b64(b"environment"))
        ])
    );
    assert!(body.get("image_url").is_none());
    let text = body["prompt"].as_str().unwrap();
    assert!(text.contains("@Image1 is a character reference for Mira. Keep her red scarf"));
    assert!(text.contains("@Image2 is a environment reference for Courtyard. Keep the stone arch"));
    assert_eq!(body["duration"], "5");
}

#[test]
fn typed_omni_video_preserves_reference_images_and_rejects_unverified_mix() {
    let dir = tempfile::tempdir().unwrap();
    let p = png(dir.path());
    let end = dir.path().join("end.png");
    std::fs::write(&end, b"ending").unwrap();
    let reply =
        || ok(json!({"steps": [{"content": [{"type": "video", "mime_type": "video/mp4", "data": b64(b"movie")}]}]}));
    let (base, sent) = serve(vec![reply(), reply()]);
    let u = using(Protocol::Gemini, &base, "gemini-omni-1.2-flash");
    let reference = ReferenceImage {
        path: p.clone(),
        role: ReferenceRole::Object,
        label: "key".into(),
        description: "Same brass key".into(),
    };
    let mut ask = Ask {
        prompt: "A key on the table".into(),
        seconds: Some(5.0),
        video_refs: Some(VideoReferences {
            reference_images: vec![
                reference.clone(),
                ReferenceImage {
                    path: end.clone(),
                    role: ReferenceRole::Style,
                    label: "lighting".into(),
                    description: String::new(),
                },
            ],
            ..VideoReferences::default()
        }),
        ..Ask::default()
    };
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Done(_)));
    let body: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    let input = body["input"].as_array().unwrap();
    assert_eq!(input.len(), 3);
    assert_eq!(input[0]["type"], "image");
    assert_eq!(input[1]["data"], b64(b"ending"));
    assert!(input[2]["text"].as_str().unwrap().contains("Image 1 is a object reference for key. Same brass key"));
    assert!(input[2]["text"].as_str().unwrap().contains("Image 2 is a style reference for lighting"));
    assert_eq!(body["response_format"]["duration"], "5s");

    ask.video_refs =
        Some(VideoReferences { start_frame: Some(p.clone()), end_frame: Some(end.clone()), reference_images: vec![] });
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Done(_)));
    let body: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    let input = body["input"].as_array().unwrap();
    assert_eq!(input[1]["data"], b64(b"ending"));
    assert!(input[2]["text"].as_str().unwrap().contains("Image 1 is the first frame"));
    assert!(input[2]["text"].as_str().unwrap().contains("Image 2 is the last frame"));

    // A mixed mode, too-long interpolation, an unknown schema, and overridden inputs never reach a provider.
    let offline = using(Protocol::Gemini, "http://127.0.0.1:1", "gemini-omni-1.2-flash");
    ask.video_refs.as_mut().unwrap().reference_images.push(reference);
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("combined keyframes"));
    ask.video_refs.as_mut().unwrap().reference_images.clear();
    ask.seconds = Some(11.0);
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("3 to 10"));
    ask.seconds = Some(5.0);
    ask.options.insert("input".into(), json!("overwrite"));
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("options.input"));
    ask.options.clear();
    let unknown = using(Protocol::Runway, "http://127.0.0.1:1", "unknown");
    assert!(start(&unknown, Kind::ImageToVideo, &ask).unwrap_err().contains("capabilities are unknown"));
}

#[test]
fn capability_registry_matches_exact_model_and_protocol_without_guessing() {
    let p = video_model_capabilities(Protocol::Gemini, "gemini-omni-1.2-flash").unwrap();
    assert_eq!(p["max_reference_images"], 6);
    assert_eq!(p["continuity_quality"], "unknown");
    assert_eq!(p["frames_with_reference_images"], "unknown");
    assert_eq!(
        video_model_capabilities(Protocol::Runway, "gemini-omni-1.2-flash").unwrap()["reference_images"],
        "unknown"
    );
    assert_eq!(
        video_model_capabilities(Protocol::Gemini, "gemini-omni-1.3-flash").unwrap()["reference_images"],
        "unknown"
    );
}

#[test]
fn kling_v4_maps_initial_and_repair_anchors_and_enforces_shared_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8]| {
        let path = tmp.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let first = file("prior.png", b"previous last frame");
    let last = file("next.png", b"next first frame");
    let character = file("character.png", b"character appearance");
    let environment = file("environment.jpg", b"environment appearance");
    let image = |bytes: &[u8], mime: &str| format!("data:{mime};base64,{}", b64(bytes));
    let fake_job = || ok(json!({"request_id": "r1", "status_url": "{base}/status", "response_url": "{base}/result"}));
    let (base, sent) = serve(vec![fake_job(), fake_job(), fake_job(), fake_job()]);
    let u = using(Protocol::Fal, &base, "kling/v4/reference-to-video");
    let mut ask = Ask {
        prompt: "Continue the scene".into(),
        seconds: Some(20.0),
        aspect: Some("4:3".into()),
        video_refs: Some(VideoReferences {
            start_frame: Some(first),
            reference_images: vec![
                ReferenceImage {
                    path: character,
                    role: ReferenceRole::Character,
                    label: "Mira".into(),
                    description: "Keep scarf".into(),
                },
                ReferenceImage {
                    path: environment,
                    role: ReferenceRole::Environment,
                    label: "Courtyard".into(),
                    description: "Keep arch".into(),
                },
            ],
            ..VideoReferences::default()
        }),
        ..Ask::default()
    };
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Job(_)));
    let (head, body) = sent.recv().unwrap();
    assert!(head.starts_with("POST /kling/v4/reference-to-video"));
    let initial: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(initial["start_image_url"], image(b"previous last frame", "image/png"));
    assert!(initial.get("end_image_url").is_none());
    assert_eq!(initial["duration"], 20);
    assert_eq!(initial["aspect_ratio"], "4:3");
    assert_eq!(
        initial["image_urls"],
        json!([image(b"character appearance", "image/png"), image(b"environment appearance", "image/jpeg")])
    );
    assert!(initial["prompt"].as_str().unwrap().contains("@Image1 is a character reference for Mira"));
    assert!(initial["prompt"].as_str().unwrap().contains("@Image2 is a environment reference for Courtyard"));

    ask.prompt = "Correct the scarf colour; keep both neighboring seams".into();
    ask.video_refs.as_mut().unwrap().end_frame = Some(last);
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Job(_)));
    let repair: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    assert_eq!(repair["start_image_url"], initial["start_image_url"]);
    assert_eq!(repair["end_image_url"], image(b"next first frame", "image/png"));
    assert_eq!(repair["image_urls"], initial["image_urls"]);
    assert!(repair["prompt"].as_str().unwrap().starts_with("Correct the scarf colour"));
    assert!(!repair["prompt"].as_str().unwrap().contains("Continue the scene"));
    assert!(!repair.as_object().unwrap().contains_key("image_url"));

    let offline = using(Protocol::Fal, "http://127.0.0.1:1", "kling/v4/reference-to-video");
    let original = ask.video_refs.clone().unwrap();
    let refs = ask.video_refs.as_mut().unwrap();
    let r = refs.reference_images[0].clone();
    refs.reference_images.resize(8, r.clone());
    assert!(matches!(start(&u, Kind::ImageToVideo, &ask).unwrap(), Started::Job(_)));
    let boundary: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    assert_eq!(boundary["image_urls"].as_array().unwrap().len(), 8);
    assert_eq!(boundary["start_image_url"], initial["start_image_url"]);
    assert_eq!(boundary["end_image_url"], repair["end_image_url"]);
    ask.video_refs.as_mut().unwrap().reference_images.resize(9, r);
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("10 total images"));
    ask.video_refs = Some(original.clone());
    ask.options.insert("middle_image_urls".into(), json!(["unbudgeted"]));
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("options.middle_image_urls"));
    ask.options.clear();
    ask.seconds = Some(31.0);
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("3 to 30"));
    ask.seconds = Some(30.0);
    ask.aspect = Some("5:4".into());
    assert!(start(&offline, Kind::ImageToVideo, &ask).unwrap_err().contains("aspect ratio"));
    let legacy =
        Ask { image: original.start_frame, prompt: "Legacy start image".into(), seconds: Some(5.0), ..Ask::default() };
    assert!(matches!(start(&u, Kind::ImageToVideo, &legacy).unwrap(), Started::Job(_)));
    let legacy: Value = serde_json::from_slice(&sent.recv().unwrap().1).unwrap();
    assert_eq!(legacy["start_image_url"], initial["start_image_url"]);
    assert_eq!(legacy["duration"], 5);
    assert!(legacy.get("image_url").is_none());
    let p = video_model_capabilities(Protocol::Fal, "kling/v4/reference-to-video").unwrap();
    assert_eq!(p["max_total_images"], 10);
    assert_eq!(p["duration_seconds"]["max"], 30);
    assert_eq!(p["live_adapter_test"], "unknown");
    assert_eq!(
        video_model_capabilities(Protocol::Runway, "kling/v4/reference-to-video").unwrap()["mapping_status"],
        "unknown"
    );
}
