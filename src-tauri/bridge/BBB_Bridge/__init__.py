# BBB_Bridge v0.6.9 - Ableton Live Remote Script for BBB Extension
# Single-threaded, non-blocking UDP server (127.0.0.1:41955) running safely on Live's main thread.

from __future__ import absolute_import, unicode_literals
import errno
import io
import json
import os
import socket
import subprocess
import sys
import time

try:
    from _Framework.ControlSurface import ControlSurface
except ImportError:
    from ableton.v2.control_surface import ControlSurface

BRIDGE_VERSION = "0.6.9"
UDP_HOST = "127.0.0.1"
UDP_PORT = 41955
INSTANCE_PORT = 41956
MAX_PACKETS_PER_TICK = 16
MAX_BROWSER_ENTRIES = 12000

SKIP_USER_LIB_FOLDERS = set([
    "samples",
    "clips",
    "projects",
    "backup",
    "ableton project info",
    "ableton folder info",
    "remote scripts",
    "grooves",
    "templates",
])

SKIP_FILE_EXTS = (
    ".wav", ".aif", ".aiff", ".mp3", ".flac", ".ogg",
    ".als", ".alc", ".mid", ".asd", ".png", ".jpg", ".jpeg", ".txt", ".pdf",
)

STRIP_EXTS = (
    ".vstpreset",
    ".aupreset",
    ".fxp",
    ".adg",
    ".adv",
    ".amxd",
    ".vst3",
    ".component",
    ".dll",
    ".vst",
)


def _strip_ext(name):
    low = name.lower()
    for ext in STRIP_EXTS:
        if low.endswith(ext):
            return name[: len(name) - len(ext)].strip()
    return name.strip()


def _safe_children(item):
    try:
        ch = getattr(item, "children", None)
        if ch is None:
            return []
        return list(ch)
    except Exception:
        return []


def _is_extension_running():
    s = None
    try:
        s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        s.settimeout(0.05)
        s.connect((UDP_HOST, INSTANCE_PORT))
        return True
    except Exception:
        return False
    finally:
        if s is not None:
            try:
                s.close()
            except Exception:
                pass


class BBBBridge(ControlSurface):
    def __init__(self, c_instance):
        super(BBBBridge, self).__init__(c_instance)
        self._running = True
        self._sock = None
        self._cache = None
        self._cache_by_uri = {}
        self._cache_time = 0.0
        self._live_version = self._read_live_version()

        self._start_udp_socket()
        self._maybe_launch_extension()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass
        try:
            self.show_message("BBB Bridge v{} ready".format(BRIDGE_VERSION))
            self.log_message("BBB_Bridge v{}: listening on {}:{}".format(BRIDGE_VERSION, UDP_HOST, UDP_PORT))
        except Exception:
            pass

    def _maybe_launch_extension(self):
        try:
            meta_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bridge_meta.json")
            if not os.path.exists(meta_path):
                return
            with io.open(meta_path, "r", encoding="utf-8") as f:
                meta = json.loads(f.read())
            if not meta.get("sync_with_ableton", True):
                return
            exe_path = (meta.get("exe_path") or "").strip()
            if not exe_path or not os.path.exists(exe_path):
                return
            if _is_extension_running():
                return

            if sys.platform.startswith("win"):
                try:
                    # CREATE_NEW_PROCESS_GROUP (0x00000200) - valid for GUI apps
                    subprocess.Popen(
                        [exe_path, "--from-ableton"],
                        creationflags=0x00000200,
                        close_fds=True,
                    )
                except Exception:
                    os.startfile(exe_path)
            elif sys.platform == "darwin":
                marker = ".app/Contents/MacOS/"
                if marker in exe_path:
                    bundle = exe_path.split(marker, 1)[0] + ".app"
                    subprocess.Popen(["open", "-g", "-a", bundle, "--args", "--from-ableton"])
                else:
                    subprocess.Popen([exe_path, "--from-ableton"], close_fds=True)
            else:
                subprocess.Popen([exe_path, "--from-ableton"], close_fds=True)
            self._log("Auto-launched BBB Extension: {}".format(exe_path))
        except Exception as e:
            self._log("Auto-launch skipped: {}".format(e))

    def _read_live_version(self):
        try:
            app = self.application()
            return "{}.{}.{}".format(
                app.get_major_version(),
                app.get_minor_version(),
                app.get_bugfix_version(),
            )
        except Exception:
            return "Live"

    def _log(self, msg):
        try:
            self.log_message("BBB_Bridge: {}".format(msg))
        except Exception:
            pass

    def _start_udp_socket(self):
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            sock.bind((UDP_HOST, UDP_PORT))
            sock.setblocking(False)
            self._sock = sock
        except Exception as e:
            self._log("UDP bind failed: {}".format(e))
            self._sock = None

    def _send_reply(self, addr, obj):
        if self._sock is None:
            return
        try:
            raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self._sock.sendto(raw, addr)
        except Exception as e:
            self._log("UDP send failed: {}".format(e))

    def _poll_tick(self):
        if not self._running:
            return
        self._poll_udp()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass

    def update_display(self):
        super(BBBBridge, self).update_display()
        self._poll_udp()

    def _poll_udp(self):
        if self._sock is None or not self._running:
            return
        handled = 0
        while handled < MAX_PACKETS_PER_TICK:
            try:
                data, addr = self._sock.recvfrom(65535)
            except socket.error as e:
                err_no = getattr(e, "errno", None)
                if err_no in (errno.EWOULDBLOCK, errno.EAGAIN, 10035, 10054):
                    break
                break
            except Exception:
                break

            handled += 1
            try:
                payload = json.loads(data.decode("utf-8", "replace"))
            except Exception as e:
                self._send_reply(addr, {"ok": False, "error": "invalid_json: {}".format(e)})
                continue

            try:
                res = self._handle_command(payload)
            except Exception as e:
                self._log("Command error: {}".format(e))
                res = {"ok": False, "error": str(e), "message": str(e)}
            self._send_reply(addr, res)

    def _handle_command(self, payload):
        cmd = payload.get("cmd", "")
        if cmd == "ping":
            return {
                "ok": True,
                "bridge_version": BRIDGE_VERSION,
                "live_version": self._live_version,
            }
        if cmd == "refresh_cache":
            self._cache = None
            self._cache_by_uri = {}
            entries = self._get_browser_entries(force_refresh=True)
            return {"ok": True, "count": len(entries)}
        if cmd == "search":
            return self._cmd_search(payload)
        if cmd == "load":
            return self._cmd_load_item(payload)
        if cmd == "split_drum_rack":
            return self._cmd_split_drum_rack()
        return {"ok": False, "error": "unknown_cmd"}

    # =====================================================================
    # Drum Rack -> Individual MIDI Tracks Splitter (Single Ctrl+Z Undo)
    # =====================================================================

    def _clip_time_bounds(self, clip):
        start_m = float(getattr(clip, "start_marker", 0.0) or 0.0)
        loop_s = float(getattr(clip, "loop_start", 0.0) or 0.0)
        length = float(getattr(clip, "length", 0.0) or 0.0)
        end_m = float(getattr(clip, "end_marker", 0.0) or 0.0)
        loop_e = float(getattr(clip, "loop_end", 0.0) or 0.0)
        start_t = min(0.0, start_m, loop_s)
        end_t = max(length, end_m, loop_e, 64.0)
        span_t = max(1.0, (end_t - start_t) + 64.0)
        return start_t, span_t

    def _get_clip_pitches(self, clip):
        pitches = set()
        start_t, span_t = self._clip_time_bounds(clip)
        if hasattr(clip, "get_notes_extended"):
            notes = None
            try:
                notes = clip.get_notes_extended(0, 128, start_t, span_t)
            except Exception:
                try:
                    notes = clip.get_notes_extended(0, 128, 0.0, span_t)
                except Exception:
                    notes = None
            if notes is not None:
                for n in notes:
                    try:
                        pitches.add(int(n.pitch))
                    except Exception:
                        pass
                return pitches
        if hasattr(clip, "get_notes"):
            try:
                raw_notes = clip.get_notes(0.0, 0, span_t, 128)
                for n in raw_notes:
                    pitches.add(int(n[0]))
            except Exception:
                pass
        return pitches

    def _remove_pitch_range(self, clip, from_pitch, pitch_span, start_t, span_t):
        if pitch_span <= 0:
            return
        if hasattr(clip, "remove_notes_extended"):
            try:
                clip.remove_notes_extended(from_pitch, pitch_span, start_t, span_t)
                return
            except Exception:
                pass
            try:
                clip.remove_notes_extended(from_pitch, pitch_span, 0.0, span_t)
                return
            except Exception:
                pass
        if hasattr(clip, "remove_notes"):
            try:
                clip.remove_notes(0.0, from_pitch, span_t, pitch_span)
            except Exception:
                pass

    def _filter_clip_to_pitches(self, clip, keep_pitches):
        start_t, span_t = self._clip_time_bounds(clip)
        sorted_keep = sorted(set(int(p) for p in keep_pitches if 0 <= int(p) <= 127))
        if not sorted_keep:
            self._remove_pitch_range(clip, 0, 128, start_t, span_t)
            return
        cur = 0
        for kp in sorted_keep:
            if kp > cur:
                self._remove_pitch_range(clip, cur, kp - cur, start_t, span_t)
            cur = kp + 1
        if cur <= 127:
            self._remove_pitch_range(clip, cur, 128 - cur, start_t, span_t)

    def _get_pad_choke_groups(self, pad):
        groups = set()
        try:
            for ch in list(pad.chains):
                cg = int(getattr(ch, "choke_group", 0) or 0)
                if cg > 0:
                    groups.add(cg)
        except Exception:
            pass
        return groups

    def _group_pads_by_choke(self, pads):
        n = len(pads)
        parent = list(range(n))

        def find(x):
            while parent[x] != x:
                parent[x] = parent[parent[x]]
                x = parent[x]
            return x

        def union(a, b):
            ra, rb = find(a), find(b)
            if ra != rb:
                parent[rb] = ra

        cg_owner = {}
        for i, p in enumerate(pads):
            for cg in self._get_pad_choke_groups(p):
                if cg in cg_owner:
                    union(cg_owner[cg], i)
                else:
                    cg_owner[cg] = i

        buckets = {}
        for i, p in enumerate(pads):
            r = find(i)
            if r not in buckets:
                buckets[r] = []
            buckets[r].append(p)

        groups = []
        for grp in buckets.values():
            grp.sort(key=lambda p: int(p.note))
            groups.append(grp)
        groups.sort(key=lambda g: int(g[0].note))
        return groups

    def _format_group_track_name(self, pad_names):
        if len(pad_names) == 1:
            return pad_names[0]
        if len(pad_names) == 2:
            return "{} / {}".format(pad_names[0], pad_names[1])
        joined3 = " / ".join(pad_names[:3])
        if len(pad_names) == 3 and len(joined3) <= 34:
            return joined3
        return "{} / {} +{}".format(pad_names[0], pad_names[1], len(pad_names) - 2)

    def _same_live_obj(self, a, b):
        if a is None or b is None:
            return False
        try:
            if a == b:
                return True
        except Exception:
            pass
        pa = getattr(a, "_live_ptr", None)
        pb = getattr(b, "_live_ptr", None)
        return pa is not None and pb is not None and pa == pb

    def _is_drum_rack(self, dev):
        if dev is None:
            return False
        try:
            if getattr(dev, "can_have_drum_pads", False):
                return True
        except Exception:
            pass
        try:
            if getattr(dev, "class_name", "") == "DrumGroupDevice":
                return True
        except Exception:
            pass
        try:
            pads = getattr(dev, "drum_pads", None)
            if pads is not None and len(list(pads)) > 0:
                return True
        except Exception:
            pass
        return False

    def _find_drum_racks_in_list(self, devices, prefix_path, incoming_chain_idx):
        found = []
        for idx, dev in enumerate(list(devices)):
            cur_path = prefix_path + [(incoming_chain_idx, idx)]
            if self._is_drum_rack(dev):
                found.append((dev, cur_path))
                continue
            try:
                has_chains = bool(getattr(dev, "can_have_chains", False))
            except Exception:
                has_chains = False
            if has_chains:
                try:
                    chains = list(getattr(dev, "chains", []))
                except Exception:
                    chains = []
                for c_idx, ch in enumerate(chains):
                    try:
                        sub_devs = list(ch.devices)
                    except Exception:
                        sub_devs = []
                    found.extend(self._find_drum_racks_in_list(sub_devs, cur_path, c_idx))
        return found

    def _find_drum_rack_on_track(self, track):
        try:
            top_devs = list(track.devices)
        except Exception:
            top_devs = []
        found = self._find_drum_racks_in_list(top_devs, [], None)
        if not found:
            return None, None
        sel_dev = None
        try:
            sel_dev = track.view.selected_device
        except Exception:
            pass
        if sel_dev is not None:
            for dev, path in found:
                if self._same_live_obj(dev, sel_dev):
                    return dev, path
        return found[0]

    def _resolve_device_path(self, track, path):
        cur_devices = list(track.devices)
        dev = None
        for chain_idx, dev_idx in path:
            if chain_idx is not None:
                if dev is None:
                    return None
                chains = list(getattr(dev, "chains", []))
                if chain_idx >= len(chains):
                    return None
                cur_devices = list(chains[chain_idx].devices)
            if dev_idx >= len(cur_devices):
                return None
            dev = cur_devices[dev_idx]
        return dev

    def _cmd_split_drum_rack(self):
        song = self.song()
        sel_track = song.view.selected_track
        if sel_track is None:
            return {"ok": False, "error": "no_track", "message": "No track selected"}

        tracks = list(song.tracks)
        orig_track = None
        orig_idx = -1
        for i, t in enumerate(tracks):
            if self._same_live_obj(t, sel_track):
                orig_track = t
                orig_idx = i
                break

        if orig_idx < 0 or orig_track is None:
            return {"ok": False, "error": "not_midi_track", "message": "Select a Drum Rack MIDI track"}

        drum_rack, drum_path = self._find_drum_rack_on_track(orig_track)

        # If a Group Track header is selected, look for a Drum Rack on its child tracks
        if drum_rack is None and getattr(orig_track, "is_foldable", False):
            for i, t in enumerate(tracks):
                if self._same_live_obj(getattr(t, "group_track", None), orig_track):
                    cand_rack, cand_path = self._find_drum_rack_on_track(t)
                    if cand_rack is not None:
                        orig_track = t
                        orig_idx = i
                        drum_rack = cand_rack
                        drum_path = cand_path
                        break

        if drum_rack is None or not drum_path:
            tname = (getattr(orig_track, "name", "") or "Track").strip()
            try:
                dnames = [getattr(d, "name", "?") for d in list(orig_track.devices)[:3]]
            except Exception:
                dnames = []
            dev_info = ", ".join(dnames) if dnames else "none"
            return {
                "ok": False,
                "error": "no_drum_rack",
                "message": "No Drum Rack on '{}' ({})".format(tname, dev_info),
            }

        if not getattr(orig_track, "has_midi_input", False):
            return {"ok": False, "error": "not_midi_track", "message": "Select a Drum Rack MIDI track"}

        drum_rack_idx = drum_path[0][1]

        populated_pads = []
        for p in list(drum_rack.drum_pads):
            try:
                if len(p.chains) > 0:
                    populated_pads.append(p)
            except Exception:
                continue

        if len(populated_pads) == 0:
            return {"ok": False, "error": "empty_drum_rack", "message": "Drum Rack is empty"}
        if len(populated_pads) == 1:
            return {"ok": False, "error": "single_pad", "message": "Only 1 pad to split"}

        # Collect all MIDI pitches used in Session + Arrangement clips on this track
        used_pitches = set()
        for slot in list(orig_track.clip_slots):
            try:
                if slot.has_clip and slot.clip is not None and slot.clip.is_midi_clip:
                    used_pitches.update(self._get_clip_pitches(slot.clip))
            except Exception:
                continue
        for clip in list(getattr(orig_track, "arrangement_clips", [])):
            try:
                if clip is not None and clip.is_midi_clip:
                    used_pitches.update(self._get_clip_pitches(clip))
            except Exception:
                continue

        active_pads = [p for p in populated_pads if int(p.note) in used_pitches]
        if len(active_pads) > 0:
            target_pads = active_pads
            had_midi_notes = True
        else:
            target_pads = populated_pads
            had_midi_notes = False

        target_pads.sort(key=lambda p: int(p.note))

        orig_name = getattr(orig_track, "name", "Drum") or "Drum"
        orig_color_idx = getattr(orig_track, "color_index", None)

        pad_groups = self._group_pads_by_choke(target_pads)
        if len(pad_groups) <= 1:
            if len(target_pads) > 1:
                return {
                    "ok": False,
                    "error": "single_choke_group",
                    "message": "All pads share one choke group",
                }
            return {"ok": False, "error": "single_pad", "message": "Only 1 pad to split"}

        track_specs = []
        choke_grouped_count = 0
        for grp in pad_groups:
            keep_notes = set()
            pad_names = []
            grp_color_idx = None
            for p in grp:
                note = int(p.note)
                keep_notes.add(note)
                pname = (getattr(p, "name", "") or "").strip()
                if not pname:
                    pname = "{} ({})".format(orig_name, note)
                pad_names.append(pname)
                if grp_color_idx is None:
                    try:
                        if len(p.chains) > 0:
                            ci = getattr(p.chains[0], "color_index", None)
                            if ci is not None and ci >= 0:
                                grp_color_idx = ci
                    except Exception:
                        pass
            if len(grp) > 1:
                choke_grouped_count += 1
            track_name = self._format_group_track_name(pad_names)
            track_specs.append((keep_notes, track_name, grp_color_idx))

        song.begin_undo_step()
        try:
            # Duplicate in reverse order so new tracks appear in natural pad order right below orig_track
            for keep_notes, track_name, track_color_idx in reversed(track_specs):
                song.duplicate_track(orig_idx)
                new_track = song.tracks[orig_idx + 1]

                # 1. Keep only pads in keep_notes (preserves choke_group interactions within track!)
                new_rack = self._resolve_device_path(new_track, drum_path)
                if new_rack is not None and self._is_drum_rack(new_rack):
                    for p in list(new_rack.drum_pads):
                        try:
                            if int(p.note) not in keep_notes and len(p.chains) > 0:
                                p.delete_all_chains()
                        except Exception:
                            pass

                # 2. Remove post-rack bus effects on split tracks (kept intact on muted original)
                for dev_i in range(len(new_track.devices) - 1, drum_rack_idx, -1):
                    try:
                        new_track.delete_device(dev_i)
                    except Exception:
                        pass

                # 3. Clean Session MIDI clips
                for slot in list(new_track.clip_slots):
                    try:
                        if slot.has_clip and slot.clip is not None and slot.clip.is_midi_clip:
                            if had_midi_notes and not (self._get_clip_pitches(slot.clip) & keep_notes):
                                slot.delete_clip()
                            else:
                                self._filter_clip_to_pitches(slot.clip, keep_notes)
                    except Exception:
                        pass

                # 4. Clean Arrangement MIDI clips
                for clip in list(getattr(new_track, "arrangement_clips", [])):
                    try:
                        if clip is not None and clip.is_midi_clip:
                            if had_midi_notes and not (self._get_clip_pitches(clip) & keep_notes):
                                try:
                                    new_track.delete_clip(clip)
                                except Exception:
                                    self._filter_clip_to_pitches(clip, keep_notes)
                            else:
                                self._filter_clip_to_pitches(clip, keep_notes)
                    except Exception:
                        pass

                # 5. Name, color & unmute
                try:
                    new_track.name = track_name
                except Exception:
                    pass
                try:
                    if track_color_idx is not None:
                        new_track.color_index = track_color_idx
                    elif orig_color_idx is not None:
                        new_track.color_index = orig_color_idx
                except Exception:
                    pass
                try:
                    new_track.mute = False
                except Exception:
                    pass

            # Mute original track to prevent doubled output
            try:
                orig_track.mute = True
            except Exception:
                pass
        finally:
            song.end_undo_step()

        try:
            if choke_grouped_count > 0:
                self.show_message(
                    "BBB: Drum Rack {} tracks split ({} choke grouped)".format(
                        len(track_specs), choke_grouped_count
                    )
                )
            else:
                self.show_message("BBB: Drum Rack {} tracks split".format(len(track_specs)))
        except Exception:
            pass
        return {
            "ok": True,
            "count": len(track_specs),
            "choke_grouped": choke_grouped_count,
            "tracks": [t[1] for t in track_specs],
        }

    # =====================================================================
    # Browser Tree Search & Direct Load
    # =====================================================================

    def _get_browser_entries(self, force_refresh=False):
        now = time.time()
        if not force_refresh and self._cache is not None and (now - self._cache_time) < 240.0:
            return self._cache

        app = self.application()
        browser = app.browser
        entries = []
        by_uri = {}

        roots = [
            ("audio_effects", getattr(browser, "audio_effects", None), 2, False, 1500),
            ("instruments", getattr(browser, "instruments", None), 2, False, 1500),
            ("midi_effects", getattr(browser, "midi_effects", None), 2, False, 800),
            ("drums", getattr(browser, "drums", None), 2, False, 1500),
            ("max_for_live", getattr(browser, "max_for_live", None), 3, False, 1500),
            ("plugins", getattr(browser, "plugins", None), 4, False, 4500),
            ("colors", getattr(browser, "colors", None), 2, False, 1500),
            ("user_library", getattr(browser, "user_library", None), 4, True, 2500),
        ]

        for root_name, root_item, max_depth, skip_samples, root_cap in roots:
            if root_item is None or len(entries) >= MAX_BROWSER_ENTRIES:
                continue
            limit_for_root = min(MAX_BROWSER_ENTRIES, len(entries) + root_cap)
            self._walk_browser(
                root_item,
                root_name=root_name,
                ancestors=[],
                parent_loadable=False,
                depth=max_depth,
                skip_samples=skip_samples,
                max_out=limit_for_root,
                out=entries,
                by_uri=by_uri,
            )

        self._cache = entries
        self._cache_by_uri = by_uri
        self._cache_time = time.time()
        return entries

    def _walk_browser(self, item, root_name, ancestors, parent_loadable, depth, skip_samples, max_out, out, by_uri):
        if len(out) >= max_out:
            return
        children = _safe_children(item)
        for child in children:
            if len(out) >= max_out:
                return
            try:
                name = getattr(child, "name", "") or ""
                uri = getattr(child, "uri", "") or ""
                is_loadable = bool(getattr(child, "is_loadable", False))
                is_folder = bool(getattr(child, "is_folder", False))
            except Exception:
                continue

            low_name = name.lower()
            if skip_samples and is_folder and not is_loadable and low_name in SKIP_USER_LIB_FOLDERS:
                continue
            if low_name.endswith(SKIP_FILE_EXTS):
                continue

            if is_loadable:
                entry = {
                    "item": child,
                    "name": name,
                    "clean_name": _strip_ext(name),
                    "uri": uri,
                    "root": root_name,
                    "ancestors": list(ancestors),
                    "is_nested_preset": parent_loadable,
                }
                out.append(entry)
                if uri and uri not in by_uri:
                    by_uri[uri] = entry

            if is_folder and depth > 1:
                next_anc = ancestors + [name] if name else ancestors
                self._walk_browser(
                    child,
                    root_name=root_name,
                    ancestors=next_anc,
                    parent_loadable=(parent_loadable or is_loadable),
                    depth=depth - 1,
                    skip_samples=skip_samples,
                    max_out=max_out,
                    out=out,
                    by_uri=by_uri,
                )

    def _score_entry(self, entry, query, label, dev_id, vendor):
        q_low = query.lower().strip()
        l_low = label.lower().strip()
        name_low = entry["name"].lower().strip()
        clean_low = entry["clean_name"].lower().strip()
        uri_low = entry["uri"].lower()
        anc_low = " / ".join(entry["ancestors"]).lower()
        root = entry["root"]
        is_nested = entry["is_nested_preset"]

        score = 0

        if dev_id:
            dev_low = dev_id.lower().strip()
            uuid_part = dev_low.rsplit(":", 1)[-1]
            if dev_low in uri_low or (len(uuid_part) >= 16 and uuid_part in uri_low):
                score += 10000

        if q_low:
            if name_low == q_low or clean_low == q_low:
                score += 1000
            elif name_low.startswith(q_low) or clean_low.startswith(q_low):
                score += 650
            elif q_low in name_low or q_low in clean_low:
                score += 420
            else:
                tokens = [t for t in q_low.split() if t]
                if len(tokens) >= 2 and all((t in clean_low or t in anc_low) for t in tokens):
                    score += 320

        if score == 0 and l_low and l_low != q_low:
            if name_low == l_low or clean_low == l_low:
                score += 850
            elif clean_low.startswith(l_low):
                score += 500
            elif l_low in clean_low:
                score += 300

        if score == 0:
            return 0

        if dev_id:
            if root == "plugins":
                score += 220
            if is_nested:
                score -= 260
        else:
            if not is_nested:
                score += 60
            if root in ("plugins", "audio_effects", "instruments", "midi_effects", "drums", "max_for_live"):
                score += 50
            elif root == "colors":
                score += 40
            elif root == "user_library":
                score += 30

        if vendor:
            v_low = vendor.lower().strip()
            if v_low and (v_low in anc_low or v_low in uri_low):
                score += 120

        if "vst3" in anc_low or "vst3" in uri_low:
            score += 35
        elif "au" in anc_low or "audiounit" in uri_low:
            score += 20

        if "fx" not in q_low:
            if clean_low.endswith(" fx") or clean_low.endswith("fx"):
                score -= 90

        score -= min(len(clean_low), 80) * 0.25
        return score

    def _find_candidates(self, query, label, dev_id, vendor, force_refresh=False):
        entries = self._get_browser_entries(force_refresh=force_refresh)
        scored = []
        seen_uris = set()

        for entry in entries:
            sc = self._score_entry(entry, query, label, dev_id, vendor)
            if sc > 0:
                key = entry["uri"] or (entry["root"] + ":" + entry["name"])
                if key in seen_uris:
                    continue
                seen_uris.add(key)
                scored.append((sc, entry))

        scored.sort(key=lambda pair: (-pair[0], len(pair[1]["clean_name"]), pair[1]["name"].lower()))
        return [pair[1] for pair in scored]

    def _cmd_search(self, payload):
        query = (payload.get("query") or "").strip()
        limit = int(payload.get("limit") or 30)
        if limit < 1:
            limit = 1
        if limit > 50:
            limit = 50
        if not query:
            return {"ok": True, "items": []}

        candidates = self._find_candidates(query, "", "", "", force_refresh=False)
        items = []
        for c in candidates[:limit]:
            sub = " / ".join(c["ancestors"][-2:]) if c["ancestors"] else c["root"]
            items.append({
                "name": c["clean_name"],
                "uri": c["uri"],
                "root": c["root"],
                "sub": sub,
            })
        return {"ok": True, "items": items}

    def _cmd_load_item(self, payload):
        uri = (payload.get("uri") or "").strip()
        query = (payload.get("query") or "").strip()
        label = (payload.get("label") or "").strip()
        dev_id = (payload.get("dev_id") or "").strip()
        vendor = (payload.get("vendor") or "").strip()
        result_index = int(payload.get("result_index") or 1)
        if result_index < 1:
            result_index = 1

        if not uri and not query and not dev_id:
            return {"ok": False, "error": "empty_query"}

        t0 = time.time()
        browser = self.application().browser

        if uri:
            self._get_browser_entries(force_refresh=False)
            target = self._cache_by_uri.get(uri)
            if target is None:
                self._get_browser_entries(force_refresh=True)
                target = self._cache_by_uri.get(uri)
            if target is not None:
                try:
                    browser.load_item(target["item"])
                    elapsed_ms = int((time.time() - t0) * 1000)
                    try:
                        self.show_message("BBB: {}".format(target["clean_name"]))
                    except Exception:
                        pass
                    return {
                        "ok": True,
                        "loaded": target["clean_name"],
                        "uri": target["uri"],
                        "root": target["root"],
                        "elapsed_ms": elapsed_ms,
                    }
                except Exception:
                    self._get_browser_entries(force_refresh=True)
                    target = self._cache_by_uri.get(uri)
                    if target is not None:
                        browser.load_item(target["item"])
                        elapsed_ms = int((time.time() - t0) * 1000)
                        return {
                            "ok": True,
                            "loaded": target["clean_name"],
                            "uri": target["uri"],
                            "root": target["root"],
                            "elapsed_ms": elapsed_ms,
                        }

        candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=False)
        if not candidates:
            candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=True)

        if not candidates:
            try:
                self.show_message("BBB: '{}' not found".format(query or label))
            except Exception:
                pass
            return {"ok": False, "error": "not_found"}

        idx = min(result_index - 1, len(candidates) - 1)
        target = candidates[idx]

        try:
            browser.load_item(target["item"])
        except Exception:
            candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=True)
            if not candidates:
                return {"ok": False, "error": "stale_not_found"}
            idx = min(result_index - 1, len(candidates) - 1)
            target = candidates[idx]
            browser.load_item(target["item"])

        elapsed_ms = int((time.time() - t0) * 1000)
        try:
            self.show_message("BBB: {}".format(target["clean_name"]))
        except Exception:
            pass
        return {
            "ok": True,
            "loaded": target["clean_name"],
            "uri": target["uri"],
            "root": target["root"],
            "elapsed_ms": elapsed_ms,
        }

    def disconnect(self):
        self._running = False
        if self._sock is not None:
            try:
                self._sock.close()
            except Exception:
                pass
            self._sock = None
        super(BBBBridge, self).disconnect()


def create_instance(c_instance):
    return BBBBridge(c_instance)
