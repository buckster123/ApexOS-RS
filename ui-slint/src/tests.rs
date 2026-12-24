//! Unit test suite for `ui-slint` (preserved across `U0` modularization + `U0` V3D/D9 guards).

pub(crate) use crate::*;

#[cfg(test)]
mod legacy_suite {
    use super::redact_ws_url;
    use super::{build_thermal_image, ironbow, parse_agent_strokes, ws_to_http};
    use super::{history_budget_label, history_label_tokens, history_usage_line};
    use super::{kind_from_ordinal, kind_from_slug, kind_ordinal, kind_slug, APP_TABLE};
    use super::{restore_geom, GeomRec, GEOM_MIN_H, GEOM_MIN_W};

    #[test]
    fn history_budget_labels_round_trip() {
        for label in ["60k", "120k", "200k", "400k", "off"] {
            let tokens = history_label_tokens(label).expect("preset label maps");
            assert_eq!(
                history_budget_label(tokens),
                label,
                "round trip for {label}"
            );
        }
        assert_eq!(
            history_label_tokens("weird"),
            None,
            "unknown labels are ignored"
        );
        assert_eq!(
            history_budget_label(150_000),
            "150k",
            "custom env budget still displays"
        );
    }

    #[test]
    fn history_usage_line_renders_and_hides() {
        let h = serde_json::json!({
            "budget": 120_000, "trim_trigger": 144_000,
            "sessions": [{ "session_id": 0, "est_tokens": 87_000 }],
        });
        assert_eq!(
            history_usage_line(&h),
            "Largest window: session 0 ≈ 87k of 120k (trims at 144k)"
        );
        let off = serde_json::json!({
            "budget": 0, "sessions": [{ "session_id": 3, "est_tokens": 12_000 }],
        });
        assert_eq!(
            history_usage_line(&off),
            "Largest window: session 3 ≈ 12k tokens (trimming off)"
        );
        assert_eq!(
            history_usage_line(&serde_json::json!({"budget": 120_000, "sessions": []})),
            ""
        );
        assert_eq!(
            history_usage_line(&serde_json::Value::Null),
            "",
            "pre-/api/history agentd"
        );
    }

    #[test]
    fn restore_geom_clamps_into_live_area() {
        // Remembered on a big display, restored on a smaller one: size caps to
        // the area, position pulls fully on-stage.
        let rec = GeomRec {
            x: 1700.0,
            y: 950.0,
            w: 900.0,
            h: 700.0,
            maximized: false,
        };
        let (x, y, w, h) = restore_geom(rec, 1024.0, 600.0);
        assert_eq!((w, h), (900.0_f32.min(1024.0), 600.0));
        assert_eq!(x, 1024.0 - w);
        assert_eq!(y, 0.0); // h fills the area → y clamps to 0
                            // Negative coords (window parked off the left edge) come back on-stage.
        let rec = GeomRec {
            x: -400.0,
            y: -50.0,
            w: 300.0,
            h: 200.0,
            maximized: false,
        };
        assert_eq!(restore_geom(rec, 1024.0, 600.0), (0.0, 0.0, 300.0, 200.0));
        // A shape already inside the area is untouched.
        let rec = GeomRec {
            x: 40.0,
            y: 30.0,
            w: 500.0,
            h: 400.0,
            maximized: true,
        };
        assert_eq!(restore_geom(rec, 1024.0, 600.0), (40.0, 30.0, 500.0, 400.0));
    }

    #[test]
    fn restore_geom_floors_sizes_and_never_invents_an_edge_when_area_dead() {
        // Pre-first-frame / broken backend: area reads 0×0. Sizes floor to the
        // frame minimums, x/y stay non-negative, and nothing clamps against a
        // fictional right/bottom edge.
        let rec = GeomRec {
            x: -10.0,
            y: 5000.0,
            w: 10.0,
            h: 10.0,
            maximized: false,
        };
        let (x, y, w, h) = restore_geom(rec, 0.0, 0.0);
        assert_eq!((x, y), (0.0, 5000.0));
        assert_eq!((w, h), (GEOM_MIN_W, GEOM_MIN_H));
    }

    #[test]
    fn reflex_table_install_updates_caps_and_removes() {
        use super::{reflex_table_install, reflex_table_remove, ReflexRec, REFLEX_MAX};
        let mut t: Vec<ReflexRec> = Vec::new();
        assert!(reflex_table_install(
            &mut t,
            "error",
            "open",
            "event-log",
            REFLEX_MAX
        ));
        assert!(reflex_table_install(
            &mut t,
            "mesh_message",
            "open",
            "mesh",
            REFLEX_MAX
        ));
        assert_eq!(t.len(), 2);
        // Same (on, app) updates in place — action swaps, ledger resets, no new row.
        t[0].fires = 5;
        assert!(reflex_table_install(
            &mut t,
            "error",
            "focus",
            "event-log",
            REFLEX_MAX
        ));
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].action, "focus");
        assert_eq!(t[0].fires, 0);
        // The cap rejects only NEW keys.
        for i in 0..REFLEX_MAX {
            reflex_table_install(
                &mut t,
                "wake_triggered",
                "open",
                &format!("app{i}"),
                REFLEX_MAX,
            );
        }
        assert_eq!(t.len(), REFLEX_MAX);
        assert!(!reflex_table_install(
            &mut t,
            "wake_triggered",
            "open",
            "one-more",
            REFLEX_MAX
        ));
        assert!(reflex_table_install(
            &mut t,
            "error",
            "close",
            "event-log",
            REFLEX_MAX
        )); // update still fine
            // Remove is keyed the same way.
        assert!(reflex_table_remove(&mut t, "mesh_message", "mesh"));
        assert!(!reflex_table_remove(&mut t, "mesh_message", "mesh"));
        assert_eq!(t.len(), REFLEX_MAX - 1);
    }

    #[test]
    fn reflex_rec_serde_uses_do_and_skips_runtime_state() {
        use super::ReflexRec;
        let rec = ReflexRec {
            on: "mesh_message".into(),
            action: "open".into(),
            app: "mesh".into(),
            fires: 3,
            last_fired: Some(std::time::Instant::now()),
        };
        let json = serde_json::to_string(&rec).unwrap();
        // The wire/file field is `do` (the tool arg name), and the cooldown
        // stamp never persists.
        assert!(json.contains("\"do\":\"open\""));
        assert!(!json.contains("last_fired"));
        let back: ReflexRec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.action, "open");
        assert_eq!(back.fires, 3);
        assert!(back.last_fired.is_none());
        // A hand-trimmed file without `fires` still loads.
        let old: ReflexRec =
            serde_json::from_str(r#"{"on":"error","do":"open","app":"event-log"}"#).unwrap();
        assert_eq!(old.fires, 0);
    }

    #[test]
    fn reflex_triggers_are_the_locked_global_set() {
        use super::{REFLEX_ACTIONS, REFLEX_TRIGGERS};
        // Mirrors apexos-tools UI_REFLEX_TRIGGERS/UI_REFLEX_ACTIONS — a drift
        // means the tool accepts a trigger the shell never fires (or vice
        // versa). Change BOTH crates together, and only additively.
        assert_eq!(
            REFLEX_TRIGGERS,
            &[
                "sensor_alert",
                "wake_triggered",
                "mesh_message",
                "mesh_node_status",
                "goal_state_changed",
                "council_started",
                "evolution_proposed",
                "error",
            ]
        );
        assert_eq!(REFLEX_ACTIONS, &["open", "focus", "close"]);
    }

    #[test]
    fn geom_rec_json_roundtrips_and_tolerates_missing_maximized() {
        let rec = GeomRec {
            x: 12.5,
            y: 30.0,
            w: 640.0,
            h: 480.0,
            maximized: true,
        };
        let json = serde_json::to_string(&rec).unwrap();
        let back: GeomRec = serde_json::from_str(&json).unwrap();
        assert!(back == rec);
        // A pre-maximized-era file (or hand-trimmed one) still loads.
        let old: GeomRec =
            serde_json::from_str(r#"{"x":1.0,"y":2.0,"w":300.0,"h":200.0}"#).unwrap();
        assert!(!old.maximized);
    }

    #[test]
    fn redact_masks_the_token_and_only_the_token() {
        assert_eq!(
            redact_ws_url("ws://localhost:8787/ws?token=a8237939428c"),
            "ws://localhost:8787/ws?token=<redacted>"
        );
        assert_eq!(
            redact_ws_url("ws://host:8787/terminal-ws?token=abc"),
            "ws://host:8787/terminal-ws?token=<redacted>"
        );
        // Token-less URLs pass through byte-identical.
        assert_eq!(
            redact_ws_url("ws://localhost:8787/ws"),
            "ws://localhost:8787/ws"
        );
    }

    #[test]
    fn app_table_is_the_ordinal_order() {
        // APP_TABLE index IS the AppKind ordinal — the adaptive-UI verbs route
        // through invoke_launch_app(ordinal), so a drift between the table and
        // kind_from_ordinal would open the wrong app.
        for (i, (kind, slug)) in APP_TABLE.iter().enumerate() {
            assert_eq!(
                kind_from_ordinal(i as i32),
                *kind,
                "ordinal {i} ({slug}) drifted"
            );
            assert_eq!(kind_ordinal(*kind), i as i32);
            assert_eq!(kind_from_slug(slug), Some(*kind));
            assert_eq!(kind_slug(*kind), *slug);
        }
        assert_eq!(APP_TABLE.len(), 24);
        // Slugs fit the u32 latch bitmasks and stay unique.
        assert!(APP_TABLE.len() <= 32);
        let mut slugs: Vec<_> = APP_TABLE.iter().map(|(_, s)| *s).collect();
        slugs.sort_unstable();
        slugs.dedup();
        assert_eq!(slugs.len(), APP_TABLE.len(), "duplicate slug in APP_TABLE");
        // Unknown slugs are inexpressible.
        assert_eq!(kind_from_slug("xterm"), None);
        assert_eq!(kind_from_slug(""), None);
    }

    #[test]
    fn imagine_job_rows_parses_the_jobs_list() {
        use super::imagine_job_rows;
        // Well-formed JobListItem rows: model stem trimmed, created_at cut to
        // date+minute (both RFC3339 and SQLite forms), error carried through.
        let v = serde_json::json!([
            { "job_id": "01ABC", "status": "done", "mode": "image_generate",
              "model": "grok-imagine-image-quality",
              "created_at": "2026-07-28T18:03:11.123Z", "error": null,
              "prompt": "marble amphitheater" },
            { "job_id": "01DEF", "status": "failed", "mode": "video_generate",
              "model": "grok-imagine-video",
              "created_at": "2026-07-28 18:05:02", "error": "upstream 500" },
        ]);
        let rows = imagine_job_rows(&v);
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            (
                "01ABC".into(),
                "image_generate".into(),
                "done".into(),
                "image-quality".into(),
                "2026-07-28 18:03".into(),
                "".into(),
                "marble amphitheater".into()
            )
        );
        assert_eq!(rows[1].3, "video");
        assert_eq!(rows[1].4, "2026-07-28 18:05");
        assert_eq!(rows[1].5, "upstream 500");
        // No prompt in the row (old node / import) → "" (backward compatible).
        assert_eq!(rows[1].6, "");
        // A row without a job_id is skipped, not a panic; non-arrays yield nothing.
        let partial = serde_json::json!([{ "status": "done" }, { "job_id": "01X" }]);
        let rows = imagine_job_rows(&partial);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "01X");
        assert_eq!(rows[0].2, "?");
        assert!(imagine_job_rows(&serde_json::json!({"not":"an array"})).is_empty());
        assert!(imagine_job_rows(&serde_json::Value::Null).is_empty());
    }

    #[test]
    fn fit_dims_preserves_aspect_and_evens() {
        use super::fit_dims;
        // Landscape 720p into a 960×720 stage → width-bound, even dims.
        assert_eq!(fit_dims(1280, 720, 960, 720), (960, 540));
        // Portrait into the same stage → height-bound.
        assert_eq!(fit_dims(720, 1280, 960, 720), (404, 720));
        // Never upscale past the source.
        assert_eq!(fit_dims(320, 240, 960, 720), (320, 240));
        // Odd results round DOWN to even (rawvideo/yuv requirement).
        let (w, h) = fit_dims(1279, 719, 640, 480);
        assert_eq!((w % 2, h % 2), (0, 0));
        // Degenerate inputs stay sane.
        assert_eq!(fit_dims(0, 0, 960, 720), (2, 2));
        assert_eq!(fit_dims(1280, 720, 0, 0), (2, 2));
    }

    #[test]
    fn parse_ffprobe_video_reads_dims_and_duration() {
        use super::parse_ffprobe_video;
        // Typical csv=p=0 output: stream line then format line.
        assert_eq!(
            parse_ffprobe_video("1280,720\n8.342000\n"),
            Some((1280, 720, 8.342))
        );
        // Missing duration (N/A on some containers) → 0.0, still playable.
        assert_eq!(parse_ffprobe_video("640,480\nN/A\n"), Some((640, 480, 0.0)));
        // Garbage / empty → None.
        assert_eq!(parse_ffprobe_video(""), None);
        assert_eq!(parse_ffprobe_video("not,numbers\n"), None);
    }

    #[test]
    fn imagine_clock_formats_mm_ss() {
        use super::imagine_clock;
        assert_eq!(imagine_clock(0.0), "0:00");
        assert_eq!(imagine_clock(8.4), "0:08");
        assert_eq!(imagine_clock(75.0), "1:15");
        assert_eq!(imagine_clock(-3.0), "0:00");
    }

    #[test]
    fn imagine_token_clean_heals_operator_forms() {
        use super::imagine_token_clean;
        // The canonical form passes through untouched.
        assert_eq!(imagine_token_clean("abc123"), "abc123");
        // Whitespace + one pair of matching quotes healed (shell-export form).
        assert_eq!(imagine_token_clean("  abc123 \n"), "abc123");
        assert_eq!(imagine_token_clean("\"abc123\""), "abc123");
        assert_eq!(imagine_token_clean("'abc123'"), "abc123");
        assert_eq!(imagine_token_clean(" \"abc123\" "), "abc123");
        // Mismatched quotes are NOT stripped (they're part of the value, honest).
        assert_eq!(imagine_token_clean("\"abc123'"), "\"abc123'");
        // Empty / whitespace-only → empty (treated as unset).
        assert_eq!(imagine_token_clean("   "), "");
        assert_eq!(imagine_token_clean("\"\""), "");
    }

    #[test]
    fn imagine_video_body_routes_by_source_kind() {
        use super::imagine_video_body;
        // T2V: no source — duration clamped 1..15, auto omits model, defaults omitted.
        let (path, body) =
            imagine_video_body("orbit shot", "auto", 8, "default", "default", "", "");
        assert_eq!(path, "/v1/videos/generations");
        assert_eq!(body["prompt"], "orbit shot");
        assert_eq!(body["duration"], 8);
        assert_eq!(body["no_wait"], true);
        assert!(body.get("model").is_none());
        assert!(body.get("image").is_none());
        assert!(body.get("resolution").is_none());
        // I2V: image source becomes a library: ref (U1); explicit knobs pass.
        let (path, body) = imagine_video_body("", "1.5", 20, "1080p", "16:9", "01JOB", "image");
        assert_eq!(path, "/v1/videos/generations");
        assert_eq!(body["image"], "library:01JOB");
        assert_eq!(body["duration"], 15); // clamped
        assert_eq!(body["model"], "1.5");
        assert_eq!(body["resolution"], "1080p");
        assert_eq!(body["aspect_ratio"], "16:9");
        // Extend: video source → the extensions route, duration clamped 2..10,
        // no resolution/aspect fields (the route doesn't take them).
        let (path, body) =
            imagine_video_body("keep panning", "auto", 15, "720p", "16:9", "01VID", "video");
        assert_eq!(path, "/v1/videos/extensions");
        assert_eq!(body["video"], "library:01VID");
        assert_eq!(body["duration"], 10); // clamped
        assert!(body.get("resolution").is_none());
        assert!(body.get("aspect_ratio").is_none());
    }

    #[test]
    fn imagine_done_note_reports_cost_and_batch() {
        use super::imagine_done_note;
        let job = serde_json::json!({ "usage": { "estimated_usd": 0.04 } });
        assert_eq!(imagine_done_note(&job, 1), "done · ~$0.04");
        assert_eq!(
            imagine_done_note(&job, 4),
            "done · ~$0.04 · 4 images in the node library (first shown)"
        );
        // No usage block → still an honest "done".
        assert_eq!(imagine_done_note(&serde_json::json!({}), 1), "done");
    }

    #[test]
    fn cut_timeline_builds_the_v1_contract() {
        use super::{cut_build_timeline, CutSeg};
        let mut clip = CutSeg::clip("01VID", "hammer strike");
        clip.in_s = 1.0;
        clip.out_s = 5.0;
        clip.gain_ix = 1; // -6dB
        clip.speed_ix = 3; // 2×
        clip.caption = "the forge wakes".into();
        let mut still = CutSeg::still("01IMG", "poster");
        still.dur_ix = 2; // 4s
        still.zoom_ix = 2; // push+ → 1.25
        let mut card = CutSeg::card();
        card.color_ix = 2; // rust
        card.caption = "FIN".into();

        let body = cut_build_timeline(&[clip, still, card], Some("01WAV"), 2, true, 1);
        assert_eq!(body["version"], 1);
        let clips = body["clips"].as_array().unwrap();
        assert_eq!(clips.len(), 3);
        // clip: trim + gain + speed + a whole-segment caption
        assert_eq!(clips[0]["job_id"], "01VID");
        assert_eq!(clips[0]["gain_db"], -6.0);
        assert_eq!(clips[0]["speed"], 2.0);
        assert_eq!(clips[0]["captions"][0]["text"], "the forge wakes");
        assert_eq!(clips[0]["captions"][0]["fontsize"], 0); // inherit
                                                            // still: kind + dur + Ken Burns
        assert_eq!(clips[1]["kind"], "still");
        assert_eq!(clips[1]["dur_s"], 4.0);
        assert_eq!(clips[1]["zoom_to"], 1.25);
        // card: color + big caption
        assert_eq!(clips[2]["kind"], "card");
        assert_eq!(clips[2]["card_color"], "#B7410E");
        assert_eq!(clips[2]["captions"][0]["fontsize"], 44);
        assert!(clips[2].get("job_id").is_none());
        // style: letterbox reveal + loudnorm; fades preset SOFT
        assert_eq!(body["style"]["letterbox_frac"], 0.12);
        assert_eq!(body["style"]["letterbox_reveal_s"], 1.5);
        assert_eq!(body["style"]["loudnorm"], true);
        assert_eq!(body["video_fade_in_s"], 0.3);
        assert_eq!(body["audio_fade_out_s"], 0.5);
        // music bed on the master clock
        assert_eq!(body["music"]["job_id"], "01WAV");
        assert_eq!(body["music"]["gain_db"], -8.0);

        // bare defaults: no style/fades/music keys at all, speed omitted at 1×
        let bare = cut_build_timeline(&[CutSeg::clip("01A", "x")], None, 0, false, 0);
        assert!(bare.get("style").is_none());
        assert!(bare.get("music").is_none());
        assert!(bare.get("video_fade_in_s").is_none());
        assert!(bare["clips"][0].get("speed").is_none());
        assert!(bare["clips"][0].get("captions").is_none());
    }

    #[test]
    fn cut_details_and_totals_read_honestly() {
        use super::{cut_detail, cut_total_label, CutSeg};
        let mut c = CutSeg::clip("01A", "x");
        assert_eq!(cut_detail(&c), "full");
        c.in_s = 1.0;
        assert_eq!(cut_detail(&c), "1.0s→end");
        c.out_s = 5.0;
        c.speed_ix = 2;
        c.gain_ix = 0;
        assert_eq!(cut_detail(&c), "1.0–5.0s · 1.5× · -12dB");
        let mut s = CutSeg::still("01B", "y");
        s.dur_ix = 1;
        s.zoom_ix = 1;
        assert_eq!(cut_detail(&s), "3s · push");

        // totals: known seconds sum (speed-adjusted); open clips flag "+?"
        let open = CutSeg::clip("01C", "z");
        assert_eq!(
            cut_total_label(&[c.clone(), s.clone()], true),
            "2 segments · ~6s · 🎵"
        );
        assert!(cut_total_label(&[open], false).ends_with("~0s+?"));
        assert_eq!(cut_total_label(&[], false), "");
    }

    #[test]
    fn edit_body_carries_library_refs() {
        use super::imagine_edit_body;
        let sources = vec![
            ("01AAA".to_string(), "a".to_string()),
            ("01BBB".to_string(), "b".to_string()),
        ];
        let body = imagine_edit_body("make it night", 2, &sources);
        assert_eq!(body["prompt"], "make it night");
        assert_eq!(body["n"], 2);
        assert_eq!(body["images"][0], "library:01AAA");
        assert_eq!(body["images"][1], "library:01BBB");
        // model/aspect stay absent — the server's edit default rules
        assert!(body.get("model").is_none());
        assert!(body.get("aspect_ratio").is_none());
        // a fourth source never leaves the client
        let four: Vec<(String, String)> = (0..4).map(|i| (format!("0{i}"), "x".into())).collect();
        assert_eq!(
            imagine_edit_body("p", 1, &four)["images"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn sonus_scoring_maps_mimes_and_briefs() {
        use super::{cut_compose_prompt, sonus_mime_for_name};
        assert_eq!(sonus_mime_for_name("dream.wav"), "audio/wav");
        assert_eq!(sonus_mime_for_name("BED.MP3"), "audio/mpeg");
        assert_eq!(sonus_mime_for_name("weird.flac"), "audio/flac");
        assert_eq!(sonus_mime_for_name("noext"), "audio/wav");
        let brief = cut_compose_prompt("3 segments · ~12s · 🎵");
        assert!(brief.starts_with("(cutting room)"));
        assert!(brief.contains("3 segments · ~12s"));
        assert!(cut_compose_prompt("").contains("empty timeline"));
    }

    #[test]
    fn cut_apply_steps_and_reopens_the_out_point() {
        use super::{cut_apply, CutSeg};
        let mut seg = CutSeg::clip("01A", "x");
        cut_apply(&mut seg, "in", "0.5");
        cut_apply(&mut seg, "in", "0.5");
        assert_eq!(seg.in_s, 1.0);
        cut_apply(&mut seg, "in", "-2.0");
        assert_eq!(seg.in_s, 0.0); // floor
                                   // out steps up from in when unset; stepping back through in reopens (0)
        seg.in_s = 1.0;
        cut_apply(&mut seg, "out", "2.0");
        assert_eq!(seg.out_s, 3.0);
        cut_apply(&mut seg, "out", "-2.0");
        assert_eq!(seg.out_s, 0.0);
        cut_apply(&mut seg, "caption", "  hello  ");
        assert_eq!(seg.caption, "hello");
        cut_apply(&mut seg, "caption-clear", "");
        assert_eq!(seg.caption, "");
        // unknown fields are a no-op, never a panic
        let before = seg.clone();
        cut_apply(&mut seg, "warp", "9");
        assert_eq!(seg, before);
    }

    #[test]
    fn arrange_rects_presets() {
        use super::{arrange_rects, ARRANGE_GAP};
        let (aw, ah) = (1200.0, 700.0);
        let g = ARRANGE_GAP;

        // focus: exactly ONE near-full rect regardless of n (applier minimizes the rest).
        let f = arrange_rects("focus", 4, aw, ah);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0], (g, g, aw - 2.0 * g, ah - 2.0 * g));

        // Any layout with one window degrades to the full rect.
        assert_eq!(arrange_rects("split", 1, aw, ah), f);
        assert_eq!(arrange_rects("grid", 1, aw, ah), f);

        // split: n equal columns, left→right, tiling the width exactly.
        let s = arrange_rects("split", 2, aw, ah);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].2, s[1].2);
        assert!(s[0].0 < s[1].0);
        let right_edge = s[1].0 + s[1].2;
        assert!(
            (right_edge - (aw - g)).abs() < 0.5,
            "columns must fill the width"
        );

        // main-side: first pane is the wide one; sides stack in one right column.
        let m = arrange_rects("main-side", 3, aw, ah);
        assert_eq!(m.len(), 3);
        assert!(
            m[0].2 > m[1].2,
            "main pane must be wider than the side panes"
        );
        assert_eq!(m[1].0, m[2].0, "side panes share the same column");
        assert!(m[1].1 < m[2].1, "side panes stack top→down");
        assert_eq!(m[0].3, ah - 2.0 * g, "main pane spans the full height");

        // grid: 4 → 2×2, uniform cells, row-major.
        let gr = arrange_rects("grid", 4, aw, ah);
        assert_eq!(gr.len(), 4);
        assert_eq!(gr[0].1, gr[1].1, "first row shares y");
        assert!(gr[2].1 > gr[0].1, "second row below the first");
        assert_eq!(gr[0].0, gr[2].0, "columns align");
        assert_eq!(gr[0].2, gr[3].2, "uniform cell width");

        // Order is priority order: rect[0] is always the main slot.
        for layout in ["split", "main-side", "grid"] {
            let r = arrange_rects(layout, 3, aw, ah);
            assert_eq!(r.len(), 3, "{layout} must place every participant");
            assert_eq!(
                (r[0].0, r[0].1),
                (g, g),
                "{layout}: main slot sits top-left"
            );
        }

        // Degenerate inputs stay sane: no rects for n=0 / unknown layout;
        // a tiny area clamps instead of going negative.
        assert!(arrange_rects("split", 0, aw, ah).is_empty());
        assert!(arrange_rects("cascade", 3, aw, ah).is_empty());
        assert!(arrange_rects("cascade", 1, aw, ah).is_empty());
        let tiny = arrange_rects("grid", 4, 50.0, 40.0);
        assert!(tiny.iter().all(|r| r.2 > 0.0 && r.3 > 0.0));
    }

    #[test]
    fn ironbow_spans_black_to_white() {
        assert_eq!(ironbow(0.0), (0, 0, 0)); // coldest → black
        assert_eq!(ironbow(1.0), (255, 255, 255)); // hottest → white
        assert_eq!(ironbow(-5.0), (0, 0, 0)); // clamped
        assert_eq!(ironbow(9.0), (255, 255, 255)); // clamped
        let (r, g, b) = ironbow(0.55); // mid → warm (red-ish, non-grey)
        assert!(r > g && r > b);
    }

    #[test]
    fn build_thermal_image_is_32x24_and_ranges() {
        // Too-short frame → None.
        assert!(build_thermal_image(&[20.0; 100]).is_none());
        // A real-size frame yields a 32×24 image; uniform input doesn't panic on /0 range.
        let img = build_thermal_image(&[25.0_f32; 768]).expect("image");
        assert_eq!(img.size().width, 32);
        assert_eq!(img.size().height, 24);
    }

    #[test]
    fn agent_strokes_parse_points_and_clamp() {
        // A freehand path; out-of-range coords clamp into 0-1.
        let strokes = parse_agent_strokes(&json!({
            "strokes": [{ "points": [[0.1, 0.2], [1.5, -0.3]], "color": "#39ff14", "width": 4 }]
        }));
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].color_hex, "#39ff14");
        assert_eq!(strokes[0].width, 4.0);
        assert_eq!(strokes[0].points, vec![(0.1, 0.2), (1.0, 0.0)]);
    }

    #[test]
    fn agent_strokes_expand_shapes() {
        // A line shape → 2 points; a rect → 5 (closed); ellipse → many.
        let parsed = parse_agent_strokes(&json!({
            "strokes": [
                { "shape": "line", "from": [0.0, 0.0], "to": [1.0, 1.0] },
                { "shape": "rect", "from": [0.2, 0.2], "to": [0.8, 0.8] },
                { "shape": "ellipse", "from": [0.1, 0.1], "to": [0.9, 0.9] }
            ]
        }));
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].points.len(), 2);
        assert_eq!(parsed[1].points.len(), 5);
        assert!(parsed[2].points.len() > 5);
        // Default colour/width when omitted.
        assert_eq!(parsed[0].color_hex, "#e6e6eb");
        assert_eq!(parsed[0].width, 3.0);
    }

    #[test]
    fn agent_strokes_drop_invalid_and_accept_xy_objects() {
        // No points + no complete shape → dropped; {x,y} object form accepted.
        let parsed = parse_agent_strokes(&json!({
            "strokes": [
                { "color": "#fff" },                                  // dropped: empty
                { "shape": "line", "from": [0.0, 0.0] },              // dropped: no `to`
                { "points": [{ "x": 0.5, "y": 0.5 }, { "x": 0.6, "y": 0.7 }] }
            ]
        }));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].points, vec![(0.5, 0.5), (0.6, 0.7)]);
    }

    #[test]
    fn rest_base_strips_token_query_and_ws_suffix() {
        // Regression: with AGENTD_TOKEN set the WS URL carries "?token=…",
        // which used to leave "/ws" mid-string so the REST base was mangled.
        assert_eq!(
            ws_to_http("ws://192.168.0.158:8787/ws?token=abc123"),
            "http://192.168.0.158:8787"
        );
        // No token (default) still works.
        assert_eq!(
            ws_to_http("ws://localhost:8787/ws"),
            "http://localhost:8787"
        );
        // TLS scheme + token.
        assert_eq!(
            ws_to_http("wss://host:8787/ws?token=x"),
            "https://host:8787"
        );
    }

    // ── Occipital follow-along reader (Phase 9) ─────────────────────────────
    use super::{
        build_occipital_render, occipital_payload, parse_reader_markdown, strip_inline_md,
    };
    use serde_json::json;

    #[test]
    fn occipital_payload_recovers_from_every_transport_shape() {
        let obj = json!({"kind": "page", "url": "https://x", "markdown": "# hi"});
        // 1. Bare object.
        assert!(occipital_payload(&obj).is_some());
        // 2. A JSON string.
        assert!(occipital_payload(&json!(obj.to_string())).is_some());
        // 3. The MCP content array agentd actually delivers (mcp.rs).
        let mcp = json!([{ "type": "text", "text": obj.to_string() }]);
        assert!(occipital_payload(&mcp).is_some());
        // Non-occipital tool output is ignored.
        assert!(occipital_payload(&json!({"ok": true, "content": "hello"})).is_none());
        assert!(occipital_payload(&json!([{ "type": "text", "text": "{\"foo\":1}" }])).is_none());
    }

    // ── Mandala tree window (Fabrica app track) ─────────────────────────────

    #[test]
    fn mandala_payload_recovers_from_every_transport_shape() {
        use super::mandala_payload;
        let obj = json!({"mandalas": [], "count": 0});
        assert!(mandala_payload(&obj).is_some());
        assert!(mandala_payload(&json!(obj.to_string())).is_some());
        let mcp = json!([{ "type": "text", "text": obj.to_string() }]);
        assert!(mandala_payload(&mcp).is_some());
        // The signature is the ARRAY — anything else is ignored.
        assert!(mandala_payload(&json!({"ok": true, "content": "hello"})).is_none());
        assert!(mandala_payload(&json!({"mandalas": "not-an-array"})).is_none());
    }

    #[test]
    fn mandala_rows_flatten_the_tree_with_depth_and_body_tags() {
        use super::build_mandala_rows;
        let p = json!({"mandalas": [{
            "mandala": 5, "lattice": "quad", "state": "open",
            "open_cells": 2, "cells_budget": 64, "epoch": 3, "fingerprint": "abc123def456",
            "orbits": 1, "orbit_synthesis": "steer 0.0.1, cancel nothing",
            "objective": "first light",
            "census": {"L:111111": 2},
            "cells": [
                {"addr": "0", "form": "spine", "state": "open"},
                {"addr": "0.0", "form": "diamond", "state": "open", "worker": 36, "barrier_timeout_s": 900},
                {"addr": "0.0.1", "form": "spine", "state": "done", "worker": 38,
                 "node": "andre-laptop", "body": "done", "measure_history": [8, 5, 2]}
            ]
        }], "count": 1});
        let (meta, rows) = build_mandala_rows(&p);
        assert_eq!(meta, "1 mandala(s) · 2 open cell(s)");
        // The header carries the whole reading; the orbit warning rides it.
        assert!(rows[0].0.contains("mandala 5"));
        assert!(rows[0].0.contains("epoch 3"));
        assert!(rows[0].0.contains("⚠ 1 orbit(s)"));
        assert_eq!(rows[0].3, "mandala");
        // Notes: objective, census, council synthesis (orbit-colored).
        assert!(rows[1].0.contains("first light"));
        assert!(rows[2].0.contains("L:111111×2"));
        assert!(rows[3].0.contains("council: steer 0.0.1"));
        assert_eq!(rows[3].2, "orbit");
        // Cells: depth = addr depth + 1 (the mandala header is depth 0); the
        // diamond styles as a gate and shows "holding" while open; the
        // remote-bodied cell carries node, live body and the measure tail.
        assert_eq!(rows[4].1, 1);
        assert_eq!(rows[5].1, 2);
        assert_eq!(rows[5].3, "gate");
        assert!(rows[5].0.contains("holding"));
        assert_eq!(rows[6].1, 3);
        assert!(rows[6].0.contains("@ andre-laptop (done)"));
        assert!(rows[6].0.contains("m 8→5→2"));
        assert_eq!(rows[6].2, "done");
        // An empty reading renders the empty hint upstream: no rows, no meta.
        let (m2, r2) = build_mandala_rows(&json!({"mandalas": [], "count": 0}));
        assert!(m2.is_empty() && r2.is_empty());
    }

    #[test]
    fn build_occipital_render_distill_cards_and_rows() {
        // A sweep: per-page cards (h2/summary/bullets/tag-quote), rule
        // separators, honest failure + backlog reporting, steerable rows.
        let r = build_occipital_render(&json!({
            "kind": "distill", "count": 2,
            "distilled": [
                {"url": "https://a", "title": "A", "summary": "What A says.",
                 "key_points": ["fact one", "fact two"],
                 "entities": ["Alpha"], "tags": ["alpha", "docs"],
                 "model": "llama3.2", "backend": "ollama", "from_cache": false},
                {"url": "https://b", "title": "B", "summary": "What B says.",
                 "key_points": [], "entities": [], "tags": [],
                 "model": "llama3.2", "backend": "ollama", "from_cache": true}
            ],
            "failed": [{"url": "https://c", "error": "needs JavaScript"}],
            "remaining": 4
        }));
        assert_eq!(r.mode, "distill");
        assert_eq!(r.title, "Distilled 2 pages");
        assert_eq!(r.badge, "", "a mixed sweep has no single freshness");
        assert!(r.meta.contains("2 pages distilled"), "meta: {}", r.meta);
        assert!(r.meta.contains("1 failed"), "meta: {}", r.meta);
        assert!(r.meta.contains("4 still undistilled"), "meta: {}", r.meta);
        assert!(r.blocks.iter().any(|(k, t, _)| k == "h2" && t == "A"));
        assert!(r
            .blocks
            .iter()
            .any(|(k, t, _)| k == "p" && t == "What A says."));
        assert!(r
            .blocks
            .iter()
            .any(|(k, t, _)| k == "bullet" && t == "fact one"));
        assert!(
            r.blocks.iter().any(|(k, t, _)| k == "quote"
                && t.contains("🏷 alpha, docs")
                && t.contains("Alpha")),
            "tag/entity line: {:?}",
            r.blocks
        );
        assert!(
            r.blocks.iter().any(|(k, _, _)| k == "rule"),
            "pages are separated"
        );
        assert!(
            r.blocks
                .iter()
                .any(|(k, t, _)| k == "quote" && t.contains("⚠") && t.contains("needs JavaScript")),
            "failures are visible: {:?}",
            r.blocks
        );
        assert_eq!(r.links.len(), 2, "each distilled page is a steerable row");
        assert_eq!(r.links[0].1, "https://a");
        assert_eq!(r.links[0].3, "ollama", "fresh distill chips its backend");
        assert_eq!(r.links[1].3, "cache", "hash-gated re-ask chips cache");

        // Single cached page → page-like identity + honest no-spend meta.
        let r = build_occipital_render(&json!({
            "kind": "distill", "count": 1,
            "distilled": [{"url": "https://a", "title": "A", "summary": "S.",
                           "key_points": [], "entities": [], "tags": ["t"],
                           "model": "llama3.2", "backend": "cache", "from_cache": true}],
            "failed": [], "remaining": 0
        }));
        assert_eq!(r.title, "A");
        assert_eq!(r.url, "https://a");
        assert_eq!(r.badge, "cache");
        assert!(r.meta.contains("no LLM spend"), "meta: {}", r.meta);
        assert_eq!(r.crumb_label, "distill: A");

        // Empty sweep → an honest empty state, not a blank pane.
        let r = build_occipital_render(&json!({
            "kind": "distill", "count": 0, "distilled": [], "failed": [], "remaining": 0
        }));
        assert!(
            r.blocks
                .iter()
                .any(|(k, t, _)| k == "quote" && t.contains("already curated")),
            "empty sweep says so: {:?}",
            r.blocks
        );

        // The payload gate admits the kind (the two-places trap).
        assert!(occipital_payload(&json!({"kind": "distill", "distilled": []})).is_some());
    }

    #[test]
    fn build_occipital_render_related_rows() {
        let r = build_occipital_render(&json!({
            "kind": "related", "url": "https://a", "title": "A",
            "count": 1, "distilled_total": 7,
            "related": [
                {"url": "https://b", "title": "B", "summary_head": "What B says.",
                 "score": 3.0, "shared_entities": ["Alpha"], "shared_tags": ["docs"]}
            ]
        }));
        assert_eq!(r.mode, "related");
        assert_eq!(r.title, "A");
        assert_eq!(r.links.len(), 1);
        assert_eq!(r.links[0].0, "B");
        assert!(
            r.links[0].2.starts_with("🏷 Alpha, docs — What B says."),
            "shared terms lead the detail: {}",
            r.links[0].2
        );
        assert_eq!(r.links[0].3, "3.0", "overlap score is the chip");
        assert!(r.meta.contains("1 connected page"), "meta: {}", r.meta);
        assert!(r.meta.contains("7 distilled in store"), "meta: {}", r.meta);
        assert_eq!(r.crumb_label, "related: A");

        // Empty neighbourhood → the meta explains, the store size disambiguates.
        let r = build_occipital_render(&json!({
            "kind": "related", "url": "https://a", "title": "A",
            "count": 0, "distilled_total": 1, "related": []
        }));
        assert!(r.links.is_empty());
        assert!(
            r.meta.contains("0 connected pages · 1 distilled in store"),
            "meta: {}",
            r.meta
        );
        assert!(occipital_payload(&json!({"kind": "related", "related": []})).is_some());
    }

    #[test]
    fn strip_inline_md_cleans_links_and_emphasis() {
        assert_eq!(
            strip_inline_md("see [the docs](https://x/y) now"),
            "see the docs now"
        );
        assert_eq!(
            strip_inline_md("**bold** and *italic* and `code`"),
            "bold and italic and code"
        );
        assert_eq!(strip_inline_md("![a cat](https://x/c.png)"), "🖼 a cat");
        // Underscores in identifiers survive (Occipital emits * for emphasis, not _).
        assert_eq!(strip_inline_md("call foo_bar_baz()"), "call foo_bar_baz()");
        // A literal bracket pair that isn't a link keeps its brackets.
        assert_eq!(strip_inline_md("array[0] value"), "array[0] value");
    }

    #[test]
    fn parse_reader_markdown_classifies_blocks() {
        let md = "# Title\n\nA para with **bold**.\n\n## Section\n\n- one\n- two\n\n> a quote\n\n```\ncode line\n```\n\n---\n";
        let blocks = parse_reader_markdown(md);
        let kinds: Vec<&str> = blocks.iter().map(|(k, _, _)| k.as_str()).collect();
        assert_eq!(
            kinds,
            ["h1", "p", "h2", "bullet", "bullet", "quote", "code", "rule"]
        );
        assert_eq!(blocks[0].1, "Title");
        assert_eq!(blocks[1].1, "A para with bold."); // emphasis stripped
        assert_eq!(blocks[6].1, "code line"); // code body verbatim
    }

    #[test]
    fn build_occipital_render_per_mode() {
        // results → live badge + ranked rows
        let r = build_occipital_render(&json!({
            "kind": "results", "query": "q", "provider": "duckduckgo", "from_cache": false,
            "results": [{"title": "T", "url": "https://a", "snippet": "s", "rank": 0}]
        }));
        assert_eq!(r.mode, "results");
        assert_eq!(r.badge, "live");
        assert_eq!(r.links[0].3, "#1"); // 1-based rank chip

        // recall → cosine score vs keyword fallback, no fetch badge
        let r = build_occipital_render(&json!({
            "kind": "recall", "query": "q",
            "hits": [
                {"url": "https://a", "title": "A", "snippet": "s", "score": 0.83},
                {"url": "https://b", "title": "B", "snippet": "s", "score": null}
            ]
        }));
        assert_eq!(r.mode, "recall");
        assert_eq!(r.badge, "");
        assert_eq!(r.links[0].3, "0.83");
        assert_eq!(r.links[1].3, "kw");

        // page (cached) → parsed blocks + page links
        let r = build_occipital_render(&json!({
            "kind": "page", "url": "https://x", "title": "X", "from_cache": true,
            "markdown": "# X\n\nbody", "links": [{"text": "next", "url": "https://n"}]
        }));
        assert_eq!(r.mode, "page");
        assert_eq!(r.badge, "cache");
        assert_eq!(r.title, "X");
        assert!(r.blocks.iter().any(|(k, t, _)| k == "h1" && t == "X"));
        assert_eq!(r.links[0].0, "next");

        // page: an inline form annotation re-kinds to a "form" affordance
        // block (brackets stripped), and salvaged is honest in the meta.
        let r = build_occipital_render(&json!({
            "kind": "page", "url": "https://x", "title": "X", "from_cache": false,
            "salvaged": true,
            "markdown": "intro\n\n[form#1 → GET /search — search \"q\" · submit \"Go\"]"
        }));
        assert!(
            r.blocks
                .iter()
                .any(|(k, t, _)| k == "form" && t.starts_with("form#1")),
            "form annotation should re-kind: {:?}",
            r.blocks
        );
        assert!(r.meta.contains("salvaged"), "meta: {}", r.meta);

        // page: JS-only wall → honest empty state, not a blank fetch
        let r = build_occipital_render(&json!({
            "kind": "page", "url": "https://spa", "title": "SPA",
            "from_cache": false, "js_required": true, "markdown": ""
        }));
        assert!(
            r.blocks
                .iter()
                .any(|(k, t, _)| k == "quote" && t.contains("JavaScript")),
            "js_required should render an honest block: {:?}",
            r.blocks
        );

        // click → page layout + the interaction in the meta line
        let r = build_occipital_render(&json!({
            "kind": "click", "element": "link:3",
            "source_url": "https://a", "target_url": "https://b",
            "url": "https://b", "title": "B", "from_cache": false, "status": null,
            "markdown": "# B\n\nlanded"
        }));
        assert_eq!(r.mode, "click");
        assert_eq!(r.badge, "live");
        assert!(
            r.meta.contains("clicked link:3 → https://b"),
            "meta: {}",
            r.meta
        );
        assert!(r.blocks.iter().any(|(k, _, _)| k == "h1"));

        // submit → form + sent fields in the meta; freshness comes from
        // `cached` (NOT `from_cache` — a POST result is never cached)
        let r = build_occipital_render(&json!({
            "kind": "submit", "source_url": "https://a",
            "form": 1, "action": "https://a/search", "method": "get",
            "sent": [{"name": "q", "value": "rust"}], "status": 200, "cached": true,
            "url": "https://a/search?q=rust", "title": "results", "markdown": "## r"
        }));
        assert_eq!(r.mode, "submit");
        assert_eq!(r.badge, "cache");
        assert!(
            r.meta.contains("form#1 GET https://a/search"),
            "meta: {}",
            r.meta
        );
        assert!(r.meta.contains("q=rust"), "meta: {}", r.meta);
        assert!(r.meta.contains("HTTP 200"), "meta: {}", r.meta);

        // dom → ordinal-badged link rows + non-clickable form rows, no badge
        let r = build_occipital_render(&json!({
            "kind": "dom", "url": "https://x", "title": "X", "from_cache": true,
            "snapshot": true, "links": [{"idx": 1, "text": "a", "url": "https://a"}],
            "forms": [{"idx": 1, "action": "https://x/s", "method": "post",
                       "fields": [{"name": "q", "kind": "text"},
                                  {"name": "csrf", "kind": "hidden"}],
                       "submit": "Send"}]
        }));
        assert_eq!(r.mode, "dom");
        assert_eq!(r.badge, "", "dom is a registry — no freshness badge");
        assert_eq!(r.links[0].3, "#1");
        let form_row = &r.links[1];
        assert_eq!(form_row.0, "form#1 → POST https://x/s");
        assert_eq!(form_row.1, "", "form rows must not be steerable");
        assert!(form_row.2.contains("text \"q\""), "detail: {}", form_row.2);
        assert!(
            !form_row.2.contains("csrf"),
            "hidden fields stay out: {}",
            form_row.2
        );
        assert!(
            form_row.2.contains("submit \"Send\""),
            "detail: {}",
            form_row.2
        );
        assert!(r.meta.contains("1 link · 1 form"), "meta: {}", r.meta);
        assert!(r.meta.contains("snapshot held"), "meta: {}", r.meta);

        // an unknown kind that slips the gate renders honestly, never as recall
        // (this probe was "distill" until the distill card landed — it needs a
        // kind that stays unrendered)
        let r = build_occipital_render(&json!({"kind": "hologram", "url": "https://x"}));
        assert!(r.title.contains("hologram"), "title: {}", r.title);
        assert_ne!(r.mode, "recall", "the two-places trap: never silent-recall");
    }
}

#[cfg(test)]
mod u0_guards_tests {
    use crate::apps::imagine::{ThumbCache, ThumbState};
    use crate::limits::MAX_IMAGINE_THUMBS;
    use crate::shell::personas::effects_high_from_env;
    use crate::ui_thread::{UiCell, UiScalar, UiThread};

    #[test]
    fn ui_thread_token_gates_uicell_and_uiscalar() {
        thread_local! {
            static SAMPLE_VEC: UiCell<Vec<i32>> = const { UiCell::new(Vec::new()) };
            static SAMPLE_FLAG: UiScalar<u32> = const { UiScalar::new(7) };
        }
        let ut = UiThread::current();
        SAMPLE_VEC.with(|c| c.borrow_mut(ut).push(42));
        assert_eq!(SAMPLE_VEC.with(|c| c.borrow(ut)[0]), 42);
        assert_eq!(SAMPLE_FLAG.with(|s| s.get(ut)), 7);
        SAMPLE_FLAG.with(|s| s.set(ut, 99));
        assert_eq!(SAMPLE_FLAG.with(|s| s.get(ut)), 99);
    }

    #[test]
    fn thumb_cache_evicts_strictly_at_cap_even_after_loading_preinsert() {
        let mut cache = ThumbCache::with_capacity(MAX_IMAGINE_THUMBS);
        for batch in 0..3 {
            let ids: Vec<String> = (0..40).map(|i| format!("job_{batch}_{i}")).collect();
            for id in &ids {
                cache.insert(id.clone(), ThumbState::Loading);
                assert!(
                    cache.len() <= MAX_IMAGINE_THUMBS,
                    "cache exceeded cap during Loading pre-insert: {}",
                    cache.len()
                );
            }
            for id in ids {
                cache.insert(id, ThumbState::Failed);
                assert!(
                    cache.len() <= MAX_IMAGINE_THUMBS,
                    "cache exceeded cap during completion update: {}",
                    cache.len()
                );
            }
        }
        assert_eq!(cache.len(), MAX_IMAGINE_THUMBS);
        assert!(!cache.contains_key("job_0_0"));
        assert!(cache.contains_key("job_2_39"));
    }

    #[test]
    fn effects_high_disables_fbo_shadows_on_linuxkms_and_honors_override() {
        assert!(!effects_high_from_env(None, Some("linuxkms")));
        assert!(!effects_high_from_env(None, Some("linuxkms-noseat")));
        assert!(!effects_high_from_env(None, Some("linuxkms-software")));
        assert!(!effects_high_from_env(None, Some("winit-femtovg")));
        assert!(!effects_high_from_env(None, Some("winit-software")));
        assert!(effects_high_from_env(None, None));
        assert!(effects_high_from_env(None, Some("winit")));
        assert!(effects_high_from_env(Some("high"), Some("linuxkms")));
        assert!(!effects_high_from_env(Some("low"), Some("winit")));
        assert!(!effects_high_from_env(Some("0"), None));
    }
}

#[cfg(test)]
mod u1_shell_wm_auth_tests {
    use crate::auth::validate_pin_digits;
    use crate::shell::personas::touch_mode_from_env;
    use crate::shell::wm::{
        clamp_window_move, clamp_window_rect, filter_app_catalog, is_double_click,
        snap_window_rect, START_CATALOG,
    };
    use crate::{Persona, APP_TABLE};

    #[test]
    fn start_catalog_covers_every_app_table_entry() {
        assert_eq!(START_CATALOG.len(), APP_TABLE.len());
        for (ord, _) in (0..APP_TABLE.len() as i32).zip(APP_TABLE.iter()) {
            assert!(
                START_CATALOG.iter().any(|&(o, _, _, _)| o == ord),
                "missing AppKind ordinal {ord} from START_CATALOG"
            );
        }
        let simple = filter_app_catalog("", false);
        assert!(simple.iter().all(|&(_, _, _, tech)| !tech));
        let full = filter_app_catalog("", true);
        assert_eq!(full.len(), APP_TABLE.len());
        let search = filter_app_catalog("mand", true);
        assert_eq!(search.len(), 1);
        assert_eq!(search[0].0, 21);
    }

    #[test]
    fn clamp_window_move_and_rect_prevent_offscreen_stranding() {
        // Dragged way off top-left and bottom-right -> always clamped on stage.
        let (x, y) = clamp_window_move(-900.0, -40.0, 600.0, 1280.0, 620.0);
        assert_eq!(x, 96.0 - 600.0);
        assert_eq!(y, 0.0);

        let (x2, y2) = clamp_window_move(2500.0, 900.0, 600.0, 1280.0, 620.0);
        assert_eq!(x2, 1280.0 - 96.0);
        assert_eq!(y2, 620.0 - 32.0);

        let (rx, ry, rw, rh) = clamp_window_rect(-50.0, -20.0, 80.0, 40.0, 800.0, 400.0);
        assert!(rw >= 220.0 && rh >= 140.0);
        assert!(ry >= 0.0 && rx >= 96.0 - rw);
    }

    #[test]
    fn snap_zones_and_double_click_behave_deterministically() {
        let (lx, ly, lw, lh, lmax) = snap_window_rect("left", 1200.0, 600.0).unwrap();
        assert_eq!((lx, ly, lw, lh, lmax), (0.0, 0.0, 600.0, 600.0, false));
        let (rx, ry, rw, rh, rmax) = snap_window_rect("right", 1200.0, 600.0).unwrap();
        assert_eq!((rx, ry, rw, rh, rmax), (600.0, 0.0, 600.0, 600.0, false));
        let (_, _, _, _, mmax) = snap_window_rect("max", 1200.0, 600.0).unwrap();
        assert!(mmax);
        assert!(snap_window_rect("bogus", 1200.0, 600.0).is_none());

        assert!(is_double_click(
            Some((3, 1_000, 120.0, 18.0)),
            3,
            1_240,
            124.0,
            20.0
        ));
        // Too slow (> 380ms) or different window or moved far -> not a double click.
        assert!(!is_double_click(
            Some((3, 1_000, 120.0, 18.0)),
            3,
            1_500,
            120.0,
            18.0
        ));
        assert!(!is_double_click(
            Some((2, 1_000, 120.0, 18.0)),
            3,
            1_150,
            120.0,
            18.0
        ));
        assert!(!is_double_click(
            Some((3, 1_000, 120.0, 18.0)),
            3,
            1_150,
            160.0,
            18.0
        ));
    }

    #[test]
    fn pin_validator_accepts_4_to_8_digits_and_touch_mode_detects_kms() {
        assert!(validate_pin_digits("123").is_err());
        assert!(validate_pin_digits("1234").is_ok());
        assert!(validate_pin_digits("123456").is_ok());
        assert!(validate_pin_digits("12345678").is_ok());
        assert!(validate_pin_digits("123456789").is_err());
        assert!(validate_pin_digits("12a4").is_err());

        assert!(touch_mode_from_env(None, Some("linuxkms"), Persona::Apex));
        assert!(touch_mode_from_env(None, Some("winit"), Persona::Mom));
        assert!(!touch_mode_from_env(None, Some("winit"), Persona::Apex));
        assert!(touch_mode_from_env(Some("1"), Some("winit"), Persona::Apex));
        assert!(!touch_mode_from_env(
            Some("0"),
            Some("linuxkms"),
            Persona::Mom
        ));
    }
}

#[cfg(test)]
mod u2_chat_sessions_settings_tests {
    use serde_json::json;

    use crate::chat::{contains_fenced_code, extract_fenced_code, replay_history_send};
    use crate::sessions::format_session_badges;
    use crate::settings::{check_json_response_ok, format_active_provider_status};

    #[test]
    fn replay_history_preserves_thinking_error_tools_and_inline_png() {
        // 1x1 transparent PNG in base64
        let png_1x1 = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
        let history = vec![
            json!({
                "role": "user",
                "content": [
                    { "type": "text", "text": "Inspect this screenshot" },
                    { "type": "image", "media_type": "image/png", "data": png_1x1 }
                ]
            }),
            json!({
                "role": "assistant",
                "content": [
                    { "type": "thinking", "thinking": "Checking image dimensions and running ls." },
                    { "type": "text", "text": "Let me check:\n```rust\nlet x = 42;\n```" },
                    { "type": "tool_use", "id": "101", "name": "read_file", "input": { "path": "/nope" } },
                    { "type": "tool_use", "id": "102", "name": "list_dir", "input": { "path": "." } }
                ]
            }),
            json!({
                "role": "user",
                "content": [
                    { "type": "tool_result", "tool_use_id": "101", "is_error": true, "content": "Permission denied" },
                    { "type": "tool_result", "tool_use_id": "102", "is_error": false, "content": "README.md" }
                ]
            }),
        ];

        let rows = replay_history_send(&history);
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].role, "user");
        assert!(
            rows[0].image_buf.is_some(),
            "inline PNG should decode off-thread"
        );
        assert_eq!(rows[1].role, "thought");
        assert!(rows[1].text.contains("Checking image dimensions"));
        assert_eq!(rows[2].role, "agent");
        assert!(contains_fenced_code(&rows[2].text));
        assert_eq!(extract_fenced_code(&rows[2].text), "let x = 42;");
        assert_eq!(rows[3].role, "tool");
        assert_eq!(rows[3].tool_status, "error");
        assert_eq!(rows[3].tool_output, "Permission denied");
        assert_eq!(rows[4].role, "tool");
        assert_eq!(rows[4].tool_status, "done");
    }

    #[test]
    fn settings_json_honesty_and_active_provider_status_never_mislead() {
        assert!(check_json_response_ok(true, &json!({ "ok": true })).is_ok());
        assert!(check_json_response_ok(true, &json!({ "models": [] })).is_ok());
        assert_eq!(
            check_json_response_ok(true, &json!({ "ok": false, "error": "bad key" })),
            Err("bad key".to_string())
        );
        assert!(check_json_response_ok(false, &json!({})).is_err());

        // Gemini node with GEMINI_API_KEY set and ANTHROPIC_API_KEY unset -> green!
        let (ok_gem, txt_gem) = format_active_provider_status("gemini", "", false, true);
        assert!(ok_gem);
        assert!(txt_gem.contains("GEMINI_API_KEY configured"));

        // ApexRouter local node with zero cloud keys -> green!
        let (ok_ar, txt_ar) =
            format_active_provider_status("apexrouter", "http://127.0.0.1:8888/v1", false, false);
        assert!(ok_ar);
        assert!(txt_ar.contains("8888"));

        // Anthropic node without ANTHROPIC_API_KEY -> honest warning!
        let (ok_an, _) = format_active_provider_status("anthropic", "", false, true);
        assert!(!ok_an);
    }

    #[test]
    fn session_badges_render_worker_mesh_agent_and_gzip() {
        let row = json!({
            "is_worker": true,
            "mesh_peer": "pi-bench",
            "agent_id": "FORGE",
            "owner": "owner",
            "gzipped": true
        });
        assert_eq!(
            format_session_badges(&row),
            "⚙ worker · 🛰 pi-bench · FORGE · owner · 🗜 gz"
        );
    }
}

#[cfg(test)]
mod u3_media_player_and_utilities_tests {
    use crate::*;
    use serde_json::json;

    #[test]
    fn ffprobe_media_parser_handles_audio_only_cover_art_and_video_ub04() {
        // Audio-only WAV/MP3 with attached MJPEG album cover art must NOT be misclassified as video!
        let audio_with_cover = json!({
            "format": { "duration": "188.42" },
            "streams": [
                { "codec_type": "audio", "sample_rate": "44100" },
                { "codec_type": "video", "width": 600, "height": 600, "disposition": { "attached_pic": 1 } }
            ]
        });
        let p_audio = parse_ffprobe_media(&audio_with_cover);
        assert!((p_audio.duration_s - 188.42).abs() < 0.01);
        assert_eq!(p_audio.video_dims, None);
        assert!(p_audio.has_audio);

        // Real MP4 video+audio stream.
        let muxed = json!({
            "format": { "duration": "12.5" },
            "streams": [
                { "codec_type": "video", "width": 1280, "height": 720, "disposition": { "attached_pic": 0 } },
                { "codec_type": "audio" }
            ]
        });
        let p_vid = parse_ffprobe_media(&muxed);
        assert_eq!(p_vid.video_dims, Some((1280, 720)));
        assert!(p_vid.has_audio);
        assert_eq!(format_media_clock(p_audio.duration_s), "3:08");
        assert!((clamp_seek_offset(0.5, 100.0) - 50.0).abs() < 0.01);
        assert_eq!(clamp_seek_offset(f32::NAN, 100.0), 0.0);
    }

    #[test]
    fn sonus_playlist_navigation_wraps_manual_and_stops_at_eof() {
        let list = vec![
            "a.mp3".to_string(),
            "b.mp3".to_string(),
            "c.mp3".to_string(),
        ];
        assert_eq!(
            next_sonus_track(&list, "a.mp3", 1, false).as_deref(),
            Some("b.mp3")
        );
        assert_eq!(next_sonus_track(&list, "c.mp3", 1, false), None);
        assert_eq!(
            next_sonus_track(&list, "c.mp3", 1, true).as_deref(),
            Some("a.mp3")
        );
        assert_eq!(
            next_sonus_track(&list, "a.mp3", -1, true).as_deref(),
            Some("c.mp3")
        );
    }

    #[test]
    fn explorer_usb_pill_tilde_and_download_collision_helpers() {
        assert_eq!(
            format_usb_pill(42 * 1024 * 1024 * 1024, 64 * 1024 * 1024 * 1024, true),
            "42.00 GB free · 📦 Courier"
        );
        assert_eq!(format_usb_pill(0, 0, false), "");
        assert_eq!(
            expand_tilde_path(
                "~/Downloads/test.wav",
                Some(std::path::Path::new("/home/andre"))
            ),
            std::path::PathBuf::from("/home/andre/Downloads/test.wav")
        );

        let dir = std::env::temp_dir().join(format!("apexos_u3_dl_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let first = unique_download_dest(&dir, "clip.mp4");
        assert_eq!(first, dir.join("clip.mp4"));
        std::fs::write(&first, b"x").unwrap();
        let second = unique_download_dest(&dir, "clip.mp4");
        assert_eq!(second, dir.join("clip (1).mp4"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn calculator_backspace_and_expression_tape_work() {
        let mut c = Calc::new();
        assert_eq!(c.key("4"), "4");
        assert_eq!(c.key("2"), "42");
        assert_eq!(c.key("5"), "425");
        assert_eq!(c.key("⌫"), "42");
        assert_eq!(c.key("*"), "42");
        assert_eq!(c.expression(), "42 ×");
        assert_eq!(c.key("3"), "3");
        assert_eq!(c.key("="), "126");
        assert_eq!(c.expression(), "42 × 3 =");
    }

    #[test]
    fn sketchpad_normalized_points_scale_cleanly_to_1000_viewbox_ub14() {
        let cmds = sketch_norm_points_to_commands(&[(0.0, 0.0), (0.5, 0.25), (1.0, 1.0)]);
        assert_eq!(cmds, "M 0 0 L 500 250 L 1000 1000");
    }
}

#[cfg(test)]
mod u4_imaginarium_studio_mk2_tests {
    use crate::apps::imagine::{
        build_blender_render_body, build_svg_render_body, classify_job_media_kind,
        cut_build_timeline_v11, cut_detail, extract_job_assets, format_estimate_pill,
        imaginarium_follow_along_payload, parse_models_catalog, CutSeg,
    };
    use crate::shell::wm::{kind_from_slug, kind_slug};
    use crate::AppKind;

    #[test]
    fn imaginarium_canonical_slug_preserves_legacy_imagine_alias() {
        assert_eq!(kind_slug(AppKind::Imagine), "imaginarium");
        assert_eq!(kind_from_slug("imaginarium"), Some(AppKind::Imagine));
        assert_eq!(kind_from_slug("imagine"), Some(AppKind::Imagine));
    }

    #[test]
    fn parse_models_catalog_and_estimate_pill_cover_mk2_providers() {
        let doc = serde_json::json!({
            "models": [
                {
                    "id": "gemini-3.1-flash-image-preview",
                    "display": "Nano Banana 3",
                    "kind": "image",
                    "provider": "google",
                    "approx_usd_unit": 0.0336
                },
                {
                    "id": "grok-imagine-video-1.5",
                    "display": "Grok Video 1.5",
                    "kind": "video",
                    "provider": "xai",
                    "approx_usd_unit": 0.14
                },
                {
                    "id": "ltx-2.5",
                    "display": "LTX-2.5",
                    "kind": "video",
                    "provider": "local",
                    "approx_usd_unit": 0.0
                }
            ],
            "blender": {
                "ready": true,
                "version": "5.2.6",
                "presets": [{ "id": "parallax_3d", "description": "2.5D parallax" }]
            },
            "svg": {
                "renderer": "resvg+ffmpeg"
            }
        });
        let parsed = parse_models_catalog(&doc);
        assert_eq!(parsed.image_models[0].0, "auto");
        assert_eq!(parsed.image_models[1].0, "gemini-3.1-flash-image-preview");
        assert_eq!(parsed.image_models[1].1, "NB3 (GEMINI)");
        assert_eq!(parsed.video_models[2].0, "ltx-2.5");
        assert!(parsed.video_models[2].1.contains("$0"));
        assert!(parsed.blender_ready);
        assert_eq!(parsed.blender_version, "5.2.6");
        assert_eq!(parsed.blender_presets[0].0, "parallax_3d");
        assert_eq!(parsed.svg_renderer, "resvg+ffmpeg");

        let (pill_free, _) = format_estimate_pill(&serde_json::json!({
            "model": "ltx-2.5",
            "estimated_usd": 0.0,
            "note": "self-hosted"
        }));
        assert_eq!(pill_free, "$0.00 local");

        let (pill_paid, summary) = format_estimate_pill(&serde_json::json!({
            "model": "grok-imagine-video-1.5",
            "estimated_usd": 1.12,
            "note": "approx $0.140/s at 720p"
        }));
        assert_eq!(pill_paid, "~$1.12");
        assert!(summary.contains("grok-imagine-video-1.5"));
    }

    #[test]
    fn classify_job_media_kind_and_extract_assets_handle_audio_and_layers() {
        let audio_job = serde_json::json!({
            "mode": "craft_export",
            "assets": [{ "kind": "audio", "mime_type": "audio/wav" }]
        });
        assert_eq!(classify_job_media_kind(&audio_job, 0), "audio");

        let speech_job = serde_json::json!({ "mode": "audio_speech" });
        assert_eq!(classify_job_media_kind(&speech_job, 0), "audio");

        let layers_job = serde_json::json!({
            "mode": "image_decompose",
            "assets": [
                { "kind": "image", "label": "bg" },
                { "kind": "image", "label": "mid" },
                { "kind": "image", "label": "fg" }
            ]
        });
        assert_eq!(classify_job_media_kind(&layers_job, 0), "image");
        let assets = extract_job_assets(&layers_job);
        assert_eq!(assets.len(), 3);
        assert_eq!(assets[0].1, "#1 bg");
        assert_eq!(assets[2].1, "#3 fg");
    }

    #[test]
    fn blender_svg_and_cutting_room_v11_builders_emit_exact_wire_contracts() {
        let bl = build_blender_render_body(
            "parallax_3d",
            "reveal_orbit",
            "obsidian_copper",
            6,
            "21:9",
            "01LAYERS",
            "image",
            "hero title shot",
        );
        assert_eq!(bl["preset"], "parallax_3d");
        assert_eq!(bl["source_job_id"], "library:01LAYERS");
        assert_eq!(bl["aspect_ratio"], "21:9");

        let bl_aud = build_blender_render_body(
            "audio_reactive",
            "push_in",
            "emerald_abyss",
            8,
            "16:9",
            "01TRACK",
            "audio",
            "",
        );
        assert_eq!(bl_aud["audio_job_id"], "library:01TRACK");

        let svg = build_svg_render_body(
            "kinetic_lyrics",
            "COGNITIVE COLONY | PURE RUST",
            "",
            "cyber_hud",
            4,
            "16:9",
            true,
            "",
        );
        assert_eq!(svg["preset"], "kinetic_lyrics");
        assert_eq!(svg["transparent"], true);
        assert_eq!(svg["cues"].as_array().unwrap().len(), 2);

        let mut muted = CutSeg::clip("01VID", "shot");
        muted.gain_ix = -1; // -96 dB mute
        assert!(cut_detail(&muted).contains("mute"));

        let tl = cut_build_timeline_v11(
            &[muted, CutSeg::still("01IMG", "still")],
            Some("01BED"),
            1,
            true,
            1,
            3, // dissolve -> auto_pad_xfade
            &[
                ("01SVG".into(), "lower_third".into()),
                ("01DEC#2".into(), "fg".into()),
            ],
        );
        assert_eq!(tl["clips"][0]["gain_db"], -96.0);
        assert_eq!(tl["style"]["default_transition"]["kind"], "dissolve");
        assert_eq!(tl["auto_pad_xfade"], true);
        let ovs = tl["image_overlays"].as_array().unwrap();
        assert_eq!(ovs.len(), 2);
        assert_eq!(ovs[0]["job_id"], "01SVG");
        assert_eq!(ovs[1]["job_id"], "01DEC");
        assert_eq!(ovs[1]["asset_index"], 2);
    }

    #[test]
    fn follow_along_sniffs_render_and_review_results_and_skips_catalog_reads() {
        assert_eq!(
            imaginarium_follow_along_payload(
                "imaginarium_models",
                &serde_json::json!({ "models": [] })
            ),
            None
        );
        let mcp_wrapped = serde_json::json!([{
            "type": "text",
            "text": "{\"job_id\":\"01NEWJOB\",\"status\":\"done\",\"mode\":\"image_generate\"}"
        }]);
        assert_eq!(
            imaginarium_follow_along_payload("imaginarium_image_generate", &mcp_wrapped),
            Some((Some("01NEWJOB".into()), false))
        );
        let review_wrapped = serde_json::json!({
            "ok": true,
            "review": { "review_id": "rev_123" }
        });
        assert_eq!(
            imaginarium_follow_along_payload("imaginarium_review_create", &review_wrapped),
            Some((None, true))
        );
    }
}

#[cfg(test)]
mod u5_vt_grid_and_telemetry_tests {
    use crate::{encode_slint_key, format_cerebro_telemetry, format_vast_telemetry, VtGrid};

    #[test]
    fn vt_grid_handles_cr_overwrite_utf8_splits_dec_graphics_and_alt_screen() {
        let mut grid = VtGrid::new(6, 30);
        // 1. `\r` progress bar overwrites in place instead of appending garbage lines.
        grid.feed(b"Building [##    ] 33%\rBuilding [######] 100%\r\n");
        assert!(grid.plain_text().contains("Building [######] 100%"));
        assert!(!grid.plain_text().contains("33%"));

        // 2. Multi-byte UTF-8 box-drawing char (`━` = E2 94 81) split across two WS chunks.
        grid.feed(&[0xE2, 0x94]);
        grid.feed(&[0x81, b'\r', b'\n']);
        assert!(grid.plain_text().contains('━'));

        // 3. DEC Special Graphics (`ESC ( 0`) box-drawing + `ESC ( B` restore.
        grid.feed(b"\x1b(0lqqk\x1b(B\r\n");
        assert!(grid.plain_text().contains("┌──┐"));

        // 4. SGR 24-bit TrueColor span + alternate screen (`?1049h` / `?1049l`) restore.
        grid.feed(b"\x1b[?1049h\x1b[2J\x1b[1;1H\x1b[1;38;2;245;158;11;48;5;234mHADRON TOP\x1b[0m");
        assert!(grid.is_alt_screen());
        let rows = grid.render_rows((226, 232, 240), (9, 11, 16), (245, 158, 11), 24);
        assert!(!rows.is_empty());
        assert!(rows[0].iter().any(|s| s.text.contains("HADRON") && s.bold));
        let hadron_span = rows[0].iter().find(|s| s.text.contains("HADRON")).unwrap();
        assert_eq!(hadron_span.fg, (245, 158, 11));
        assert!(hadron_span.has_bg);

        // Leave alternate screen -> primary buffer returns intact!
        grid.feed(b"\x1b[?1049l");
        assert!(!grid.is_alt_screen());
        assert!(grid.plain_text().contains("Building [######] 100%"));
        assert!(!grid.plain_text().contains("HADRON TOP"));
    }

    #[test]
    fn vt_encode_slint_key_handles_ctrl_alt_arrows_and_ignores_bare_modifiers() {
        assert_eq!(encode_slint_key("c", true, false, false), vec![0x03]);
        assert_eq!(encode_slint_key("d", true, false, false), vec![0x04]);
        assert_eq!(encode_slint_key("x", false, true, false), b"\x1bx".to_vec());
        assert_eq!(
            encode_slint_key("\u{F700}", false, false, false),
            b"\x1b[A".to_vec()
        );
        assert_eq!(
            encode_slint_key("\u{F700}", false, false, true),
            b"\x1bOA".to_vec()
        );
        // Bare Shift / Ctrl modifier PUA codepoints emit zero bytes.
        assert!(encode_slint_key("\u{F710}", false, false, false).is_empty());
    }

    #[test]
    fn u5_vast_and_cerebro_telemetry_formatters_render_honest_states() {
        let idle = serde_json::json!({ "status": "idle" });
        assert_eq!(format_vast_telemetry(&idle), ("idle".into(), String::new()));

        let ready = serde_json::json!({
            "status": "ready",
            "recipe": "vllm-qwen3-32b",
            "cost_per_hr": 0.48
        });
        let (st, banner) = format_vast_telemetry(&ready);
        assert_eq!(st, "ready");
        assert!(banner.contains("vllm-qwen3-32b"));
        assert!(banner.contains("$0.48/hr"));

        let cerebro = serde_json::json!({
            "online": true,
            "total_memories": 1420,
            "total_links": 3890,
            "embed_model": "BAAI/bge-small-en-v1.5",
            "jepa": { "enabled": true, "step_count": 312, "maturity_gamma": 0.84, "last_surprise_z": 2.41 },
            "l5": { "enabled": true, "btsp_memories": 19, "nascent_spines": 7, "mature_rem_spines": 12, "rpe_alerts": 2 },
            "topology": { "enabled": true, "max_dim": 4, "four_simplices": 6, "unconed_cavities": 1 }
        });
        let (ok, head, jepa, l5, topo) = format_cerebro_telemetry(&cerebro);
        assert!(ok);
        assert!(head.contains("1420 memories") && head.contains("bge-small-en-v1.5"));
        assert!(jepa.contains("312 steps") && jepa.contains("z 2.41"));
        assert!(l5.contains("19 BTSP") && l5.contains("2 RPE"));
        assert!(topo.contains("6 4-simplices") && topo.contains("1 cavities"));
    }
}

#[cfg(test)]
mod u6_fabrica_council_and_apexnet_tests {
    use crate::{
        build_fabrica_inspector_cells, format_apexnet_connectivity, format_council_agent_meta,
        format_courier_telemetry, format_evidence_drawer, parse_council_detail_rounds,
    };

    #[test]
    fn fabrica_inspector_surfaces_k_stall_barrier_timer_orbit_council_and_64bit_sessions_ub17() {
        let worker_sid: u64 = (1u64 << 62) + 42;
        let doc = serde_json::json!({
            "slots_used": 2,
            "slots_cap": 4,
            "workers": [
                {
                    "worker_id": 11,
                    "batch": 3,
                    "session": worker_sid.to_string(),
                    "state": "parked",
                    "task": "audit mesh replay",
                    "step": 2
                },
                {
                    "worker_id": 99,
                    "batch": 8,
                    "session": ((1u64 << 62) + 99).to_string(),
                    "state": "running",
                    "task": "standalone fanout row",
                    "step": 1
                }
            ],
            "mandalas": [{
                "mandala": 7,
                "lattice": "quad",
                "state": "open",
                "objective": "harden ApexNET",
                "verify": "cargo test --locked",
                "open_cells": 1,
                "cells_budget": 16,
                "epoch": 2,
                "orbits": 1,
                "orbit_council": "mnd7e2",
                "orbit_synthesis": "revive 0.1 and narrow scope",
                "cells": [
                    {
                        "addr": "0.1",
                        "form": "forge",
                        "state": "open",
                        "worker": 11,
                        "created_epoch": 1000,
                        "barrier_timeout_s": 600,
                        "barrier_opened": false,
                        "measure": "cargo test 2>&1 | grep -c FAILED",
                        "measure_history": [5, 5, 6]
                    }
                ]
            }]
        });

        let (summary, slots, cells) = build_fabrica_inspector_cells(&doc, 1120);
        assert!(summary.contains("1 mandala(s)") && summary.contains("2 worker(s)"));
        assert_eq!(slots, "SLOTS 2/4");
        let orbit_row = cells
            .iter()
            .find(|c| c.orbit_council == "mnd7e2")
            .expect("orbit deep-link row");
        assert!(orbit_row.headline.contains("revive 0.1"));

        let forge_cell = cells
            .iter()
            .find(|c| c.worker_id == 11)
            .expect("mandala cell w11");
        assert!(forge_cell.k_stall, "5 -> 5 -> 6 must flag K-stall");
        assert_eq!(forge_cell.session_id, worker_sid.to_string());
        assert!(forge_cell.badges.contains("barrier 8m0s"));
        assert!(forge_cell.badges.contains("m 5→5→6"));

        // Standalone non-mandala workers are surfaced too!
        assert!(cells.iter().any(|c| c.worker_id == 99));

        let ev = format_evidence_drawer(&serde_json::json!({
            "evidence": {
                "state": "done",
                "task": "audit mesh replay",
                "summary": "ReplayTable 16-slot persistence verified",
                "artifacts": ["docs/apexnet.md"],
                "episode": "ep_123"
            }
        }));
        assert!(ev.contains("ReplayTable 16-slot") && ev.contains("docs/apexnet.md"));
    }

    #[test]
    fn council_detail_parser_splits_prior_round_accordions_from_active_round() {
        assert_eq!(
            format_council_agent_meta(Some("gemini"), Some("models/gemini-2.5-pro")),
            "gemini · gemini-2.5-pro"
        );
        let evs = vec![
            serde_json::json!({"type": "round_start", "round": 1}),
            serde_json::json!({"type": "agent_done", "round": 1, "agent": "AZOTH", "text": "R1 azoth"}),
            serde_json::json!({"type": "round_done", "round": 1, "convergence": 0.52, "agreements": ["keep framing frozen"]}),
            serde_json::json!({"type": "round_start", "round": 2}),
            serde_json::json!({"type": "agent_done", "round": 2, "agent": "AZOTH", "text": "R2 azoth final"}),
            serde_json::json!({"type": "round_done", "round": 2, "convergence": 0.91, "agreements": ["ship U6"]}),
        ];
        let (prior, conv, agr, latest) = parse_council_detail_rounds(&evs);
        assert_eq!(prior.len(), 1);
        assert_eq!(prior[0].0, 1);
        assert_eq!(prior[0].1, 52);
        assert!(prior[0].3.contains("[AZOTH]: R1 azoth"));
        assert!((conv - 0.91).abs() < 0.01);
        assert_eq!(agr, "ship U6");
        assert_eq!(latest.get("AZOTH").unwrap(), "R2 azoth final");
    }

    #[test]
    fn apexnet_and_courier_formatters_surface_tier_brainstem_and_sticks_ub18() {
        let conn = serde_json::json!({
            "state": "minimal",
            "transports": [
                { "id": "wifi_lan", "health": "down" },
                { "id": "ble_gossip", "health": "up" }
            ],
            "mesh_link": {
                "connected_bridges": 1,
                "rx_frames": 84,
                "tx_frames": 19,
                "brainstem": { "node_id": 3, "neighbors": 2, "outbox_queued": 1 }
            }
        });
        let (tier, tr, up, head, det) = format_apexnet_connectivity(&conn);
        assert_eq!(tier, "minimal");
        assert!(tr.contains("ble_gossip: up"));
        assert!(up);
        assert!(head.contains("radio #3"));
        assert!(det.contains("2 air neighbor(s)") && det.contains("rx 84"));

        let cour = serde_json::json!({
            "psk_present": true,
            "outbox_pending": 2,
            "delivered_count": 5,
            "mounted_sticks": ["/var/lib/agentd/workspace/media/APEX-01"]
        });
        let (chead, cdet) = format_courier_telemetry(&cour);
        assert!(chead.contains("2 queued") && chead.contains("1 stick(s)"));
        assert!(cdet.contains("ready") && cdet.contains("5 delivered"));
    }
}

mod u7_hadron_and_astro_ui_tests {
    use crate::{
        astro_follow_along_detected, decode_astro_plate_rgba, filter_app_catalog,
        hadron_follow_along_run_id, hadron_isotope_label, hadron_ring_radius_px, kind_from_ordinal,
        kind_from_slug, parse_astro_state_snapshot, parse_hadron_poll_snapshot,
        parse_hadron_run_choices, project_synchrotron_pip, AppKind, HADRON_STAGE_H_PX,
        HADRON_STAGE_W_PX,
    };

    #[test]
    fn u7_ordinals_slugs_and_persona_visibility_match_decisions_q2_q3() {
        assert_eq!(kind_from_ordinal(22), AppKind::Hadron);
        assert_eq!(kind_from_ordinal(23), AppKind::Astro);
        assert_eq!(kind_from_slug("hadron"), Some(AppKind::Hadron));
        assert_eq!(kind_from_slug("astro"), Some(AppKind::Astro));
        assert_eq!(kind_from_slug("apex-astro"), Some(AppKind::Astro));

        // Decision Q3: everyone sees ApexAstro (`is_tech = false`), while Decision Q2
        // keeps Hadron under Deep Tech (`is_tech = true`).
        let simple = filter_app_catalog("", false);
        assert!(simple.iter().any(|&(ord, _, _, _)| ord == 23));
        assert!(!simple.iter().any(|&(ord, _, _, _)| ord == 22));
        let full = filter_app_catalog("", true);
        assert!(full.iter().any(|&(ord, _, _, _)| ord == 22));
    }

    #[test]
    fn synchrotron_pips_counter_rotate_on_exact_ring_circle_perimeters() {
        for (ring, expected_r) in [
            ("linac", 27.0_f32),
            ("ps", 50.0),
            ("sps", 73.0),
            ("lhc", 96.0),
        ] {
            assert_eq!(hadron_ring_radius_px(ring), expected_r);
            let (mx, my) = project_synchrotron_pip(ring, "matter", "P3", 1, 0);
            let dx_px = (mx - 0.5) * HADRON_STAGE_W_PX;
            let dy_px = (my - 0.5) * HADRON_STAGE_H_PX;
            let dist = (dx_px * dx_px + dy_px * dy_px).sqrt();
            assert!(
                (dist - expected_r).abs() < 0.5,
                "ring {ring} pip drifted off circular perimeter: dist={dist} vs r={expected_r}"
            );
        }

        // At octant P3 (90° from top P1), Matter (↻ clockwise) sits on the right (+x)
        // while Antimatter (↺ counter-clockwise) mirrors to the left (-x)!
        let (mx, _) = project_synchrotron_pip("sps", "matter", "P3", 0, 0);
        let (ax, _) = project_synchrotron_pip("sps", "antimatter", "P3", 0, 0);
        assert!(mx > 0.5, "matter ↻ should project clockwise (+x): {mx}");
        assert!(
            ax < 0.5,
            "antimatter ↺ should project counter-clockwise (-x): {ax}"
        );
        assert!(((mx - 0.5) + (ax - 0.5)).abs() < 1e-4);

        assert_eq!(hadron_isotope_label(Some("Hydrogen"), 900), "H");
        assert_eq!(hadron_isotope_label(Some("argon"), 50), "Ar");
        assert_eq!(hadron_isotope_label(None, 240), "He");
        assert_eq!(hadron_isotope_label(None, 1250), "Ar");
    }

    #[test]
    fn parse_hadron_poll_and_follow_along_extract_s3_d24_and_particles() {
        let poll = serde_json::json!({
            "run_id": "f7b018c8-bc8c-43fc-8f02-92842860b407",
            "task": "harden COBS framing against adversarial fuzzing",
            "reaction": "pp -> H + He",
            "coulomb_ignitions": 2,
            "phase": "circulating",
            "current_ring": "sps",
            "target_ring": "lhc",
            "total_orbits": 3,
            "total_tokens": 24800,
            "cloud_tokens": 18000,
            "local_tokens": 6800,
            "wavefronts": [["apexos-mesh-proto"], ["apexos-mesh-bridge"]],
            "active_wavefront_idx": 1,
            "cross_crate_backtracks": 0,
            "energy_summary": {
                "last_collision_passed": true,
                "collision_passed_tests": 14,
                "collision_total_tests": 14,
                "min_composite": 0.92
            },
            "s3_homeostat": {
                "u": 0.18,
                "ema_failure": 0.09,
                "permits": 4,
                "max_permits": 4,
                "diff_cap": 320,
                "s3_ema_sparkline": [0.35, 0.20, 0.09]
            },
            "cognitive": {
                "jepa_steps": 12,
                "jepa_maturity_gamma": 0.64,
                "peak_surprise_z": 3.4,
                "l5_it_tokens": 600,
                "l5_pt_tokens": 1200,
                "schemas_matched": 3,
                "schemas_minted": 1,
                "micro_dreams": 1
            },
            "particles": [
                {
                    "id": "p-1",
                    "package_name": "apexos-mesh-bridge",
                    "module_name": "cobs",
                    "polarity": "matter",
                    "ring": "sps",
                    "octant": "P5",
                    "element_tier": "carbon",
                    "coulomb_active": true,
                    "fissioned": false,
                    "orbit": 3,
                    "loc": 420,
                    "composite": 0.94,
                    "energy": { "kinetic": 1.0, "focus": 0.92, "luminosity": 0.95, "coherence": 0.89 },
                    "last_diagnostic": ""
                },
                {
                    "id": "p-fissioned",
                    "module_name": "old_monolith",
                    "polarity": "matter",
                    "fissioned": true,
                    "loc": 1400
                }
            ],
            "feed": [
                { "tag": "COLLIDE", "ok": true, "summary": "14/14 blind Antimatter tests passed" }
            ]
        });

        let snap = parse_hadron_poll_snapshot(&poll);
        assert_eq!(snap.phase, "circulating");
        assert_eq!(snap.current_ring, "sps");
        assert!(snap.reaction_line.contains("2↯ Coulomb"));
        assert!(snap.tokens_line.contains("cloud 18000"));
        assert!(snap.collision_line.contains("14/14"));
        assert!(snap
            .wavefront_line
            .contains("TT10 Wavefront 2/2: apexos-mesh-bridge"));
        assert!(snap.s3_line.contains("permits 4/4"));
        assert_eq!(snap.s3_sparkline.len(), 3);
        assert!(snap.cognitive_line.contains("D24 JEPA"));
        assert_eq!(
            snap.particles.len(),
            1,
            "fissioned ancestors must be filtered"
        );
        assert_eq!(snap.pips.len(), 1);
        assert_eq!(snap.pips[0].label, "C");
        assert!(snap.pips[0].coulomb);
        assert_eq!(snap.feed.len(), 1);

        let choices = parse_hadron_run_choices(&serde_json::json!({
            "runs": [{ "run_id": "f7b018c8-bc8c-43fc-8f02-92842860b407", "current_ring": "lhc", "status": "extracted" }]
        }));
        assert_eq!(choices.len(), 1);
        assert_eq!(choices[0].2, "extracted");

        assert_eq!(
            hadron_follow_along_run_id("hadron_start", &poll),
            Some(Some("f7b018c8-bc8c-43fc-8f02-92842860b407".to_string()))
        );
        assert_eq!(
            hadron_follow_along_run_id("read_file", &serde_json::json!({})),
            None
        );
    }

    #[test]
    fn parse_astro_snapshot_unwraps_aux_response_and_flags_oslo_band_aurora() {
        let state_doc = serde_json::json!({
            "ok": true,
            "hud_online": false,
            "station": "nur",
            "plate_name": "ZTF26abc_triplet.png",
            "plate_title": "ZTF26abc · PSF-diff SNR 14.2",
            "space_weather": {
                "status": "ok",
                "summary": "Substorm onset over Nurmijärvi (60.5°N Oslo-band): |dB/dt|=78.4 nT/min, Bz=-11.2 nT",
                "data": {
                    "alert_level": "substorm_alert",
                    "kiosk_alert_recommended": true,
                    "latest_mag": { "bz_gsm_nt": -11.2 },
                    "latest_plasma": { "speed_kms": 612.0 },
                    "latest_kp": { "kp": 5.67 },
                    "magnetometer": {
                        "station": "NUR",
                        "station_name": "Nurmijärvi (60.5°N Oslo-band)",
                        "latest_db_dt_nt_min": -78.4,
                        "max_abs_db_dt_60m_nt_min": 84.1
                    }
                }
            },
            "dsn": { "summary": "DSS-54 tracking Voyager 1 (X-band -159.2 dBm)" },
            "seismo": { "summary": "IU.KONO Kongsberg quiet (RMS 18.4 counts)" },
            "digest": { "summary": "3 high-surprise ZTF optical transients queued" }
        });

        let parsed = parse_astro_state_snapshot(&state_doc);
        assert_eq!(parsed.station, "NUR");
        assert!(parsed.aurora_alert);
        assert!(parsed.aurora_banner.contains("NORDIC AURORA"));
        assert_eq!(parsed.mag_dbdt_label, "78.4 nT/min");
        assert_eq!(parsed.kp_label, "Kp 5.7");
        assert_eq!(parsed.bz_label, "-11.2 nT");
        assert_eq!(parsed.wind_label, "612 km/s");
        assert!(parsed.weather_summary.contains("Nurmijärvi"));
        assert!(parsed.dsn_line.contains("Voyager 1"));
        assert!(parsed.seismo_line.contains("Kongsberg"));
        assert!(parsed.digest_line.contains("ZTF"));

        // Verify off-thread PNG -> SharedPixelBuffer<Rgba8Pixel> decoder (`D9`)
        let mut png_bytes = Vec::new();
        {
            let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([245, 158, 11, 255]));
            let mut cur = std::io::Cursor::new(&mut png_bytes);
            img.write_to(&mut cur, image::ImageFormat::Png).unwrap();
        }
        let buf = decode_astro_plate_rgba(&png_bytes).expect("decoded 4x3 sky plate");
        assert_eq!((buf.width(), buf.height()), (4, 3));
        assert!(astro_follow_along_detected("astro_space_weather"));
        assert!(!astro_follow_along_detected("hadron_poll"));
    }

    #[test]
    fn uicell_clone_before_if_let_avoids_rust2021_else_reborrow_panic() {
        use crate::{UiCell, UiThread};
        use std::rc::Rc;

        thread_local! {
            static LAZY_SLOT: UiCell<Option<Rc<Vec<i32>>>> = const { UiCell::new(None) };
        }
        let ut = UiThread::current();
        for round in 0..2 {
            let existing = LAZY_SLOT.with(|c| c.borrow(ut).clone());
            if let Some(rc) = existing {
                assert_eq!(*rc, vec![1, 2, 3]);
                assert_eq!(round, 1);
            } else {
                assert_eq!(round, 0);
                LAZY_SLOT.with(|c| *c.borrow_mut(ut) = Some(Rc::new(vec![1, 2, 3])));
            }
        }
    }

    #[test]
    fn all_24_apps_launch_and_render_in_desktop_and_focus_without_recursion_panic() {
        use slint::platform::software_renderer::{
            LineBufferProvider, MinimalSoftwareWindow, RepaintBufferType, Rgb565Pixel,
        };
        use slint::platform::{Platform, WindowAdapter};
        use slint::{ComponentHandle, Model};
        use std::rc::Rc;
        use std::sync::atomic::AtomicBool;
        use std::sync::{Arc, Mutex};

        struct HeadlessPlatform {
            win: Rc<MinimalSoftwareWindow>,
        }
        impl Platform for HeadlessPlatform {
            fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
                Ok(self.win.clone())
            }
        }

        struct LineSink<'a>(&'a mut [Rgb565Pixel]);
        impl LineBufferProvider for &mut LineSink<'_> {
            type TargetPixel = Rgb565Pixel;
            fn process_line(
                &mut self,
                _line: usize,
                range: core::ops::Range<usize>,
                render_fn: impl FnOnce(&mut [Self::TargetPixel]),
            ) {
                render_fn(&mut self.0[range]);
            }
        }

        let sw_win = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        sw_win.set_size(slint::PhysicalSize::new(1280, 720));
        let _ = slint::platform::set_platform(Box::new(HeadlessPlatform {
            win: sw_win.clone(),
        }));

        let ut = crate::UiThread::current();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();

        let ui = crate::AppWindow::new().unwrap();
        crate::wire_personas(&ui);
        // Simulate `linuxkms` kiosk environment flags (`Palette.touch_mode = true`, `effects_high = false`)
        ui.global::<crate::Palette>().set_touch_mode(true);
        ui.global::<crate::Palette>().set_effects_high(false);

        let messages = Rc::new(slint::VecModel::default());
        ui.set_messages(slint::ModelRc::from(messages.clone()));
        crate::MESSAGES.with(|m| *m.borrow_mut(ut) = Some(messages.clone()));

        crate::wire_notifications(&ui, ut);
        ui.set_sys_stats(crate::empty_sys_stats());

        let windows: Rc<slint::VecModel<crate::WindowDesc>> = Rc::new(slint::VecModel::default());
        ui.set_windows(slint::ModelRc::from(windows.clone()));
        crate::WINDOWS.with(|w| *w.borrow_mut(ut) = Some(windows.clone()));
        crate::wm_launch(&ui, &windows, crate::AppKind::Chat);

        // Bind a dead loopback port so background HTTP/WS probes fail fast with zero external traffic
        let (ws_tx, _ws_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let shared = crate::SharedCtx {
            rt: rt.handle().clone(),
            http: Arc::new(reqwest::Client::new()),
            http_base: "http://127.0.0.1:9".to_string(),
            ws_tx,
            tts_enabled: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(crate::AppState::default())),
        };

        let _ = crate::wire_terminal(&ui, rt.handle());
        crate::wire_window_manager(
            &ui,
            &windows,
            rt.handle(),
            "ws://127.0.0.1:9/terminal-ws".to_string(),
        );
        crate::wire_chat(&ui, &messages, &shared);
        crate::wire_occipital(&ui, &shared);
        crate::wire_fabrica(&ui, &shared);
        crate::wire_council(&ui, &shared);
        crate::wire_imagine(&ui, &shared);
        crate::wire_sessions(&ui, &shared);
        crate::wire_identity(&ui, ut, &shared);
        crate::wire_voice(&ui, &shared);
        crate::wire_settings(&ui, &shared);
        crate::wire_telemetry_and_mesh(&ui, &shared);
        crate::wire_audio_and_sonus(&ui, &shared);
        crate::wire_explorer_and_notes(&ui, &shared);
        crate::wire_calc_and_sketch(&ui, &shared);
        crate::wire_hadron(&ui, &shared);
        crate::wire_astro(&ui, &shared);

        let mut line_buf = vec![Rgb565Pixel(0); 1280];
        let mut pump_frame = || {
            slint::platform::update_timers_and_animations();
            sw_win.request_redraw();
            sw_win.draw_if_needed(|renderer| {
                renderer.render_by_line(&mut LineSink(&mut line_buf));
            });
        };

        pump_frame();

        // 1. Desktop mode: open & render EVERY single AppKind (`0..=23`)
        ui.set_shell_mode(crate::ShellMode::Desktop);
        for &(kind, slug) in crate::APP_TABLE {
            let ord = crate::kind_ordinal(kind);
            ui.set_start_menu_open(true);
            pump_frame();
            ui.invoke_launch_app(ord);
            ui.set_start_menu_open(false);
            pump_frame();
            assert!(
                crate::app_kind_is_visible(&ui, kind),
                "Desktop mode failed to launch/render app {slug} (ord={ord})"
            );

            if kind == crate::AppKind::Terminal {
                // Exercise live VT100/ANSI cell-grid rendering & resize callback
                crate::TERM_GRID.with(|g| {
                    g.borrow_mut(ut).feed(
                        b"\x1b]0;apex1@ApexOS-RS: ~\x07\x1b[01;32mapex1@ApexOS-RS\x1b[00m:\x1b[01;34m~\x1b[00m$ ls -la\r\ndrwxr-xr-x 4 agentd apexos-workspace 4096 Dec 24 02:00 .\r\n",
                    );
                });
                ui.global::<crate::TerminalBridge>()
                    .invoke_resize_grid(92, 26);
                assert_eq!(ui.global::<crate::TerminalBridge>().get_cols(), 92);
                assert_eq!(ui.global::<crate::TerminalBridge>().get_grid_rows(), 26);
                assert!(
                    ui.global::<crate::TerminalBridge>().get_rows().row_count() >= 26,
                    "TerminalBridge.rows should project >= 26 VT rows"
                );
                // Advance past the 350ms geometry sampler Timer so `triggered =>` also runs deterministically
                std::thread::sleep(std::time::Duration::from_millis(370));
                pump_frame();
                let auto_cols = ui.global::<crate::TerminalBridge>().get_cols();
                assert!(
                    (24..=220).contains(&auto_cols),
                    "350ms Timer should auto-size cols from live stage width, got {auto_cols}"
                );
            }
        }

        // Close non-Chat windows cleanly
        let open_ids: Vec<i32> = (0..windows.row_count())
            .filter_map(|i| windows.row_data(i))
            .filter(|w| w.kind != crate::AppKind::Chat)
            .map(|w| w.id)
            .collect();
        for id in open_ids {
            ui.invoke_close_window(id);
        }
        pump_frame();

        // 2. Focus mode (7" appliance kiosk): switch through & render EVERY AppKind (`0..=23`)
        ui.set_shell_mode(crate::ShellMode::Focus);
        for &(kind, slug) in crate::APP_TABLE {
            let ord = crate::kind_ordinal(kind);
            ui.invoke_launch_app(ord);
            pump_frame();
            assert!(
                crate::app_kind_is_visible(&ui, kind),
                "Focus mode failed to switch/render app {slug} (ord={ord})"
            );
        }

        crate::kill_terminal_ws();
    }
}
