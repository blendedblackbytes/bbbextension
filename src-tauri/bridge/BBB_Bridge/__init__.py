# BBB_Bridge - Ableton Live Remote Script for BBB Extension
# Connects Ableton Live's internal Browser API directly to BBB Extension via local UDP (127.0.0.1:41955).

from __future__ import absolute_import, unicode_literals
import json
import queue
import socket
import threading
import time

try:
    from _Framework.ControlSurface import ControlSurface
except ImportError:
    from ableton.v2.control_surface import ControlSurface

BRIDGE_VERSION = "0.5.0"
UDP_HOST = "127.0.0.1"
UDP_PORT = 41955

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


class BBBBridge(ControlSurface):
    def __init__(self, c_instance):
        super(BBBBridge, self).__init__(c_instance)
        self._running = True
        self._cmd_queue = queue.Queue()
        self._sock = None
        self._thread = None
        self._cache = None
        self._cache_time = 0.0
        self._live_version = self._read_live_version_main_thread()

        self._start_udp_server()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass
        try:
            self.show_message("BBB Bridge v{} ready".format(BRIDGE_VERSION))
            self.log_message("BBB_Bridge: initialized on {}:{}".format(UDP_HOST, UDP_PORT))
        except Exception:
            pass

    def _read_live_version_main_thread(self):
        try:
            app = self.application()
            return "{}.{}.{}".format(
                app.get_major_version(),
                app.get_minor_version(),
                app.get_bugfix_version(),
            )
        except Exception:
            return "Live"

    def _start_udp_server(self):
        try:
            sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            sock.bind((UDP_HOST, UDP_PORT))
            sock.settimeout(0.2)
            self._sock = sock
            self._thread = threading.Thread(target=self._udp_loop, name="BBBBridgeUDP")
            self._thread.daemon = True
            self._thread.start()
        except Exception as e:
            self._log("UDP bind failed: {}".format(e))

    def _log(self, msg):
        try:
            self.log_message("BBB_Bridge: {}".format(msg))
        except Exception:
            pass

    def _udp_loop(self):
        # Strictly pure-Python thread: never calls Ableton Live C++ API directly.
        while self._running and self._sock is not None:
            try:
                data, addr = self._sock.recvfrom(65535)
            except socket.timeout:
                continue
            except Exception:
                if not self._running:
                    break
                time.sleep(0.1)
                continue

            try:
                payload = json.loads(data.decode("utf-8", "replace"))
            except Exception as e:
                self._send_reply(addr, {"ok": False, "error": "invalid_json: {}".format(e)})
                continue

            cmd = payload.get("cmd", "")
            if cmd == "ping":
                self._send_reply(addr, {
                    "ok": True,
                    "bridge_version": BRIDGE_VERSION,
                    "live_version": self._live_version,
                })
                continue

            self._cmd_queue.put((payload, addr))

    def _send_reply(self, addr, obj):
        if self._sock is None:
            return
        try:
            raw = json.dumps(obj, ensure_ascii=False).encode("utf-8")
            self._sock.sendto(raw, addr)
        except Exception:
            pass

    def _poll_tick(self):
        if not self._running:
            return
        self._drain_queue()
        try:
            self.schedule_message(1, self._poll_tick)
        except Exception:
            pass

    def update_display(self):
        super(BBBBridge, self).update_display()
        self._drain_queue()

    def _drain_queue(self):
        while True:
            try:
                payload, addr = self._cmd_queue.get_nowait()
            except queue.Empty:
                break
            try:
                res = self._handle_command(payload)
            except Exception as e:
                self._log("Command error: {}".format(e))
                res = {"ok": False, "error": str(e)}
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
            entries = self._get_browser_entries(force_refresh=True)
            return {"ok": True, "count": len(entries)}
        if cmd == "load":
            return self._cmd_load_item(payload)
        return {"ok": False, "error": "unknown_cmd"}

    def _get_browser_entries(self, force_refresh=False):
        now = time.time()
        if not force_refresh and self._cache is not None and (now - self._cache_time) < 180.0:
            return self._cache

        app = self.application()
        browser = app.browser
        entries = []

        roots = [
            ("plugins", getattr(browser, "plugins", None), 4, False),
            ("audio_effects", getattr(browser, "audio_effects", None), 3, False),
            ("instruments", getattr(browser, "instruments", None), 3, False),
            ("midi_effects", getattr(browser, "midi_effects", None), 3, False),
            ("max_for_live", getattr(browser, "max_for_live", None), 3, False),
            ("drums", getattr(browser, "drums", None), 2, False),
            ("colors", getattr(browser, "colors", None), 2, False),
            ("user_library", getattr(browser, "user_library", None), 4, True),
        ]

        for root_name, root_item, max_depth, skip_samples in roots:
            if root_item is None:
                continue
            self._walk_browser(
                root_item,
                root_name=root_name,
                ancestors=[],
                parent_loadable=False,
                depth=max_depth,
                skip_samples=skip_samples,
                out=entries,
            )

        self._cache = entries
        self._cache_time = now
        return entries

    def _walk_browser(self, item, root_name, ancestors, parent_loadable, depth, skip_samples, out):
        children = _safe_children(item)
        for child in children:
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

            if is_loadable:
                out.append({
                    "item": child,
                    "name": name,
                    "clean_name": _strip_ext(name),
                    "uri": uri,
                    "root": root_name,
                    "ancestors": list(ancestors),
                    "is_nested_preset": parent_loadable,
                })

            if is_folder and depth > 1:
                next_anc = ancestors + [name] if name else ancestors
                self._walk_browser(
                    child,
                    root_name=root_name,
                    ancestors=next_anc,
                    parent_loadable=(parent_loadable or is_loadable),
                    depth=depth - 1,
                    skip_samples=skip_samples,
                    out=out,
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

        # 1. Exact deviceId / UUID match inside BrowserItem.uri
        if dev_id:
            dev_low = dev_id.lower().strip()
            uuid_part = dev_low.rsplit(":", 1)[-1]
            if dev_low in uri_low or (len(uuid_part) >= 16 and uuid_part in uri_low):
                score += 10000

        # 2. Name matching against query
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

        # 3. Contextual tie-breakers
        if dev_id:
            if root == "plugins":
                score += 220
            if is_nested:
                score -= 260
        else:
            if not is_nested:
                score += 60
            if root in ("plugins", "audio_effects", "instruments", "midi_effects", "max_for_live"):
                score += 50
            elif root == "colors":
                score += 40

        if vendor:
            v_low = vendor.lower().strip()
            if v_low and (v_low in anc_low or v_low in uri_low):
                score += 120

        # Prefer VST3 over VST2 when both exist
        if "vst3" in anc_low or "vst3" in uri_low:
            score += 35
        elif "au" in anc_low or "audiounit" in uri_low:
            score += 20

        # Avoid picking "Serum 2 FX" when user searched "Serum 2" (without "fx")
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

    def _cmd_load_item(self, payload):
        query = (payload.get("query") or "").strip()
        label = (payload.get("label") or "").strip()
        dev_id = (payload.get("dev_id") or "").strip()
        vendor = (payload.get("vendor") or "").strip()
        result_index = int(payload.get("result_index") or 1)
        if result_index < 1:
            result_index = 1

        if not query and not dev_id:
            return {"ok": False, "error": "empty_query"}

        t0 = time.time()
        candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=False)
        if not candidates:
            candidates = self._find_candidates(query, label, dev_id, vendor, force_refresh=True)

        if not candidates:
            try:
                self.show_message("BBB: '{}' not found in browser".format(query or label))
            except Exception:
                pass
            return {"ok": False, "error": "not_found"}

        idx = min(result_index - 1, len(candidates) - 1)
        target = candidates[idx]
        browser = self.application().browser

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
            self.show_message("BBB: Loaded {}".format(target["clean_name"]))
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
