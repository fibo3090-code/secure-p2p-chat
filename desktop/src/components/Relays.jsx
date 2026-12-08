// Relays settings section. A relay is a blind byte-broker that pairs two peers when neither
// can dial the other; a relayed conversation is still an end-to-end-encrypted,
// fingerprint-verified DM. Only actions the backend backs are offered; saved
// relays and live routes do not exist yet, so they show as explicit empty states.
import { useState } from "react";
import { Icon } from "../lib/Icon.jsx";
import { toast } from "../lib/toast.js";

// The crate that provides `--relay-server` (client/src/main.rs); users paste this.
const LOCAL_RELAY_CMD = "cargo run --release -p p2pem-classic -- --relay-server --port 9000";

function Copyable({ value }) {
  const [done, setDone] = useState(false);
  // writeText is async: await it, or "Copied ✓" shows when nothing was copied.
  async function copy() {
    try {
      await navigator.clipboard?.writeText(value);
      setDone(true);
      setTimeout(() => setDone(false), 1200);
    } catch {
      toast("Could not copy — select the text and copy it manually.", "error");
    }
  }
  return (
    <div className="rl-cmd">
      <code>{value}</code>
      <button className="copy-btn" title={done ? "Copied" : "Copy"} aria-label={done ? "Copied" : "Copy"}
        onClick={copy}><Icon name={done ? "check" : "copy"} size={15} /></button>
    </div>
  );
}

// Relays are a Settings section, not a top-level destination: most people
// never need one (an invite link carries the route), and a rail button for
// them made the app look like it needed infrastructure before it could chat.
// Pairing itself lives in New connection › Advanced › "Via relay"; this section
// explains what a relay is, sends you there, and says how to run your own.
export function RelaysSection({ onPair }) {
  return (
    <section className="set-block" id="set-relays" aria-labelledby="set-relays-h">
      <h2 className="set-h" id="set-relays-h">Relays</h2>
      <p className="set-note">
        A relay lets you reach someone when neither of you can accept a direct
        connection, with no port forwarding. It is a blind broker: it forwards bytes
        only. Your conversation stays end-to-end encrypted and fingerprint-verified,
        and the relay never sees what you say (it does see both IP addresses).
      </p>
      <div className="set-row">
        <span className="set-row-txt">
          <span className="set-row-label">Talk through a relay</span>
          <span className="set-row-hint">
            One of you opens a session on a relay and shares the token it gives; the
            other connects with that token.
          </span>
        </span>
        <span className="set-row-actions">
          <button className="set-change" onClick={() => onPair && onPair("connect")}>
            <Icon name="satellite" size={14} /> Connect with a token
          </button>
          <button className="set-change" onClick={() => onPair && onPair("host")}>
            <Icon name="radio" size={14} /> Open a relay session
          </button>
        </span>
      </div>
      {/* A build command is for people running infrastructure, not for
          someone who installed the app: it waits behind a disclosure. */}
      <details className="card card-details set-relay-own">
        <summary className="card-title">Run your own relay</summary>
        <p className="card-lead">
          Host one on a machine you both can reach — a small VPS or a box on your network.
          It stores nothing. From a checkout of the source:
        </p>
        <Copyable value={LOCAL_RELAY_CMD} />
      </details>
    </section>
  );
}
