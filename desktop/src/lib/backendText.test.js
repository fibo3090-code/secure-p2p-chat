import { describe, it, expect, afterEach } from "vitest";
import { localizeBackend, translateKnown, humanizeOsError } from "./backendText.js";
import { untranslated } from "../../scripts/backend-text-coverage.js";
import { setLanguage } from "../i18n/index.js";

afterEach(() => setLanguage("en"));

describe("localizeBackend", () => {
  it("drops toasts that only repeat what the screen already shows", () => {
    for (const m of [
      "Connecting to 127.0.0.1:12345",
      "Listening on port 12345",
      "Chat deleted",
      "Stopped hosting",
      "Fingerprint verification required",
      "Fingerprint verification required (2 waiting)",
      "Connection established!",
    ]) expect(localizeBackend(m)).toBeNull();
  });

  it("turns a raw connection error into a reason a person can act on", () => {
    expect(localizeBackend("Connection error: Connection failed: Connection refused (os error 111)"))
      .toBe("Connection failed: nobody is listening at that address. Check it, or ask them to start listening.");
    expect(localizeBackend("Connection error: Network receive error: early eof"))
      .toBe("Connection failed: the other side closed the connection.");
    expect(localizeBackend("Connection error: Connection failed: The other side runs a version of the app that is too old to connect securely (1.16 or earlier). It must be updated to 1.17 or later."))
      .toBe("Connection failed: the other side's app is too old (1.16 or earlier). It must be updated.");
  });

  it("explains a port that is already taken", () => {
    expect(localizeBackend("Could not listen on port 12345: Address already in use (os error 98)"))
      .toMatch(/^Could not listen on port 12345: that port is already used/);
    expect(localizeBackend("Stopped hosting — Could not listen on port 9: Address already in use (os error 98)"))
      .toMatch(/^Stopped listening: Could not listen on port 9: that port is already used/);
    // Unlocking reopens the door even when the listener cannot come back.
    expect(localizeBackend("Accepting new peers, but could not listen on port 9: Could not listen on port 9: Address already in use (os error 98)"))
      .toMatch(/^Accepting new peers again, but listening on port 9 failed: that port is already used/);
  });

  // Reworded Rust falls through in English with nothing turning red; this
  // reads the Rust sources and names every sentence without a pattern.
  it("knows every sentence the Rust side can show", () => {
    expect(untranslated()).toEqual([]);
  });

  it("translates community notices, warnings and sizes", () => {
    setLanguage("fr");
    expect(localizeBackend("SECURITY WARNING: Maya answered with a key that is not the one in their invite"))
      .toBe("Alerte de sécurité : ce n'est pas la clé de l'invitation de Maya.");
    expect(localizeBackend("you are sending too fast — wait a moment and try again"))
      .toBe("Vous envoyez trop vite. Attendez un instant, puis réessayez.");
  });

  it("translates the sentences a user meets", () => {
    setLanguage("fr");
    expect(localizeBackend("Maya disconnected")).toBe("Connexion avec Maya terminée");
    expect(localizeBackend("Connection to Maya lost")).toBe("Connexion avec Maya perdue");
    expect(localizeBackend("Maya disconnected — 2 messages did not get through and will be sent again when you reconnect"))
      .toBe("Connexion avec Maya terminée — 2 messages ne sont pas arrivés ; ils repartiront à la reconnexion");
    // The specific sentence first: "Blocked …" used to swallow it.
    expect(localizeBackend("Blocked contact Maya tried to connect — refused")).toBe("Connexion de Maya refusée : vous l'avez bloqué");
    expect(localizeBackend("Blocked Maya")).toBe("Vous avez bloqué Maya");
    expect(localizeBackend("Connected to 10.0.0.2:12345")).toBe("Connecté à 10.0.0.2:12345");
    expect(localizeBackend("File received: photo.png")).toBe("Fichier reçu : photo.png");
    expect(localizeBackend("Could not save your communities: No space left on device (os error 28)"))
      .toBe("Impossible d'enregistrer vos communautés : No space left on device");
    expect(localizeBackend("the server could not save this change; try again"))
      .toBe("La communauté n'a pas pu enregistrer ce changement. Réessayez.");
    expect(localizeBackend("Sent 3 messages written while offline")).toBe("3 messages écrits hors ligne envoyés");
    expect(localizeBackend("Connection error: early eof")).toBe("Échec de la connexion : l'autre côté a fermé la connexion.");
  });

  it("translates what a cut connection leads to", () => {
    setLanguage("fr");
    expect(localizeBackend("The connection to Maya ended before they confirmed your safety code"))
      .toBe("La connexion avec Maya s'est terminée avant la confirmation de votre code de sécurité");
    expect(localizeBackend("No confirmation that this file arrived: a.pdf")).toBe("Rien ne confirme que ce fichier est arrivé : a.pdf");
    expect(localizeBackend("File may not have been delivered (connection error): a.pdf"))
      .toBe("Le fichier n'a peut-être pas été distribué (connexion perdue) : a.pdf");
    expect(localizeBackend("File may not have been delivered (blocked this contact): a.pdf"))
      .toBe("Le fichier n'a peut-être pas été distribué (vous avez bloqué cette personne) : a.pdf");
    expect(localizeBackend("Incoming file: a.pdf (1.50 MB) — accept or decline it in the conversation"))
      .toBe("Fichier entrant : a.pdf (1,5 Mo) — acceptez-le ou refusez-le dans la conversation");
    expect(localizeBackend("Connection error: Relay connection failed: Relay refused connection: Unknown relay token"))
      .toMatch(/^Échec de la connexion : ce code de relais n'est pas utilisé/);
  });

  it("drops a 'file sent' the file card already shows, before the peer saved it", () => {
    expect(localizeBackend("File sent: photo.png")).toBeNull();
  });

  it("keeps an unknown message, minus OS error codes", () => {
    expect(localizeBackend("Something odd happened (os error 5)")).toBe("Something odd happened");
  });
});

describe("translateKnown", () => {
  it("is undefined for a sentence it does not know, so callers can fall back", () => {
    expect(translateKnown("Connection refused")).toBeUndefined();
    expect(translateKnown("Wrong password")).toBe("Wrong password.");
  });
});

describe("humanizeOsError", () => {
  it("strips the prefixes and codes of an error it cannot explain", () => {
    expect(humanizeOsError("Network error: weird thing (os error 22)")).toBe("weird thing");
  });
});
