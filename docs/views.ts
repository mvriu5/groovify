import mark from './images/mark.svg'
import screenshot from './images/app.png'
import orbit from './images/cover-0.jpg'
import harbor from './images/cover-1.jpg'
import velvet from './images/cover-2.jpg'

export const covers = [orbit, harbor, velvet]
export const header = `
<header class="mast wrap">
    <a class="brand" href="./" data-view="home"><img src="${mark}" width="43" height="40" alt="">Groovify</a>
    <nav aria-label="Hauptmenü">
      <a href="./" data-view="home" data-section="features">Features</a>
      <a href="./" data-view="home" data-section="faq">FAQ</a>
      <a href="https://github.com/mvriu5/groovify">GitHub ↗</a>
    </nav>
    <a class="btn" href="./" data-view="download">Download <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 2v14m-6-6 6 6 6-6M3 16v5h18v-5"/></svg></a>
  </header>
`
export const landing = `
<main id="home">
    <section class="hero wrap">
      <div class="intro">
        <h1>Nur du.<br>Und <em>Musik.</em></h1>
        <p>Groovify ist dein schlanker Spotify-Player für macOS und Windows. Ohne Podcasts, ohne Ablenkung.</p>
        <div class="actions">
          <a class="btn orange" href="./" data-view="download"><svg width="21" height="21" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true"><path d="M12 2v14m-6-6 6 6 6-6M3 16v5h18v-5"/></svg>Groovify laden</a>
          <a href="./" data-view="home" data-section="features">Mehr erfahren <span>↓</span></a>
        </div>
      </div>
      <div class="deck" role="group" aria-label="Hörproben">
        <div class="art" aria-hidden="true">
          <div class="disc"><div class="label">Groovify<br><i>33 ⅓</i></div></div>
          <div class="sleeve">
            <img src="${covers[0]}" alt="" fetchpriority="high">
            <span>Slow Orbit</span><small>MIRA FANE</small>
            <b>GRV — 001</b>
          </div>
        </div>
        <div class="transport">
          <button aria-label="Vorige Hörprobe"><svg viewBox="0 0 24 24"><path d="M4 4h3v16H4zm16 0L8 12l12 8z"/></svg></button>
          <button aria-label="Hörprobe abspielen" class="listen"><svg viewBox="0 0 24 24"><path d="M6 3v18l15-9z"/></svg></button>
          <button aria-label="Nächste Hörprobe"><svg viewBox="0 0 24 24"><path d="M17 4h3v16h-3zM4 4v16l12-8z"/></svg></button>
          <div class="wave" aria-hidden="true"></div>
          <span aria-live="polite">Slow Orbit <span>· Mira Fane</span></span>
        </div>
      </div>
    </section>
    <div class="strip" aria-hidden="true"><div><span>Native App</span><span>Spotify Connect</span><span>Keine Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span><span>Native App</span><span>Spotify Connect</span><span>Keine Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span><span>Native App</span><span>Spotify Connect</span><span>Keine Podcasts</span><span>Made with Rust</span><span>macOS & Windows</span></div></div>
    <section class="preview wrap" id="features">
      <div>
        <h2>Deine Musik.<br>Auf einen Blick.</h2>
        <p>Spring mit Strg + K zur Suche oder stöbere in deinen Playlists. Drei animierte Balken zeigen dir, welcher Song läuft. Fahr mit der Maus über die Zeitleiste, um vor dem Springen die genaue Zeit zu sehen.</p>
      </div>
      <figure><img src="${screenshot}" width="1120" height="760" loading="lazy" alt="Groovify mit geöffneten Lieblingssongs und der Wiedergabeleiste"><figcaption>Bereits geladene Listen öffnen sich aus dem lokalen Speicher.</figcaption></figure>
    </section>
    <section class="gallery" aria-labelledby="gallery-title">
      <div class="wrap">
        <h2 id="gallery-title">Wie klingt Farbe?</h2>
        <p>Beim Songwechsel blendet Groovify das neue Cover ein und färbt die Playerleiste sanft mit. Wähle eine Platte und probier den Farbwechsel aus.</p>
        <div class="albums">
          <button aria-pressed="true"><img src="${covers[0]}" alt="" loading="lazy">Slow Orbit</button>
          <button aria-pressed="false"><img src="${covers[1]}" alt="" loading="lazy">Glass Harbor</button>
          <button aria-pressed="false"><img src="${covers[2]}" alt="" loading="lazy">Velvet Static</button>
        </div>
        <div class="album-actions">
          <button class="btn" id="sample">▶ Hörprobe</button>
          <button class="enlarge">Vollbild ↗</button>
        </div>
        <p class="album-tip">In der App öffnet F die Coveransicht.</p>
      </div>
      <dialog aria-label="Coveransicht">
        <form method="dialog"><button aria-label="Vollbild schließen">×</button></form>
        <img alt="" src="${covers[0]}">
        <strong>Slow Orbit</strong>
      </dialog>
    </section>
    <section class="controls" id="steuerung" aria-labelledby="controls-title">
  <div class="wrap controls-layout">
    <div class="controls-copy">
      <h2 id="controls-title">Alles im Griff.</h2>
      <p>Steuere die Musik auf deinem Handy, Rechner oder Lautsprecher. Beim Arbeiten hält der schwebende Mini-Player Cover, Titel und Wiedergabetasten in Reichweite.</p>
      <dl>
        <div><dt>Play / Pause</dt><dd>Leertaste</dd></div>
        <div><dt>Song wechseln</dt><dd><span data-mod>Strg</span> + ← / →</dd></div>
        <div><dt>Lautstärke</dt><dd><span data-mod>Strg</span> + ↓ / ↑</dd></div>
      </dl>
    </div>
    <div class="controls-demo" role="group" aria-label="Tastenkürzel ausprobieren" aria-describedby="controls-hint">
      <div class="controls-deck">
        <div class="controls-display">
          <div class="controls-info" role="status" aria-atomic="true">
            <span class="controls-track">Slow Orbit</span>
            <span class="controls-volume">65 %</span>
          </div>
          <div class="controls-spectrum" aria-hidden="true"></div>
        </div>
        <div class="controls-keys">
          <button type="button" data-key="Space" aria-label="Pausieren">
            <svg viewBox="0 0 32 20" fill="currentColor" aria-hidden="true"><path d="M2 2v16l13-8zM19 2h4v16h-4zM26 2h4v16h-4z"/></svg>
          </button>
          <button type="button" data-key="ArrowLeft" aria-label="Vorheriger Song">←</button>
          <button type="button" data-key="ArrowUp" aria-label="Lauter">↑</button>
          <button type="button" data-key="ArrowDown" aria-label="Leiser">↓</button>
          <button type="button" data-key="ArrowRight" aria-label="Nächster Song">→</button>
        </div>
      </div>
      <p id="controls-hint">Stumme Demo · Klicke eine Taste und probiere die Kürzel aus.</p>
    </div>
  </div>
</section>

    <section class="night" aria-labelledby="night-title">
      <div class="wrap">
        <div class="clockface" aria-hidden="true">
          <svg viewBox="0 0 200 200">
            <circle cx="100" cy="100" r="95" pathLength="120"/>
          </svg>
          <svg class="elapsed" viewBox="0 0 200 200">
            <circle cx="100" cy="100" r="95" pathLength="120"/>
          </svg>
          <span>30:00</span>
        </div>
        <div class="night-copy">
          <h2 id="night-title">Noch ein Song.<br><em>Dann schlafen.</em></h2>
          <p>Der Einschlaftimer pausiert die Musik nach deiner Wunschzeit oder am Ende des aktuellen Songs.</p>
          <div class="durations" role="group" aria-label="Vorschau des Einschlaftimers">
            <button aria-pressed="false">15 min</button>
            <button aria-pressed="true">30 min</button>
            <button aria-pressed="false">45 min</button>
            <button aria-pressed="false">60 min</button>
            <button aria-pressed="false">Titelende</button>
          </div>
          <small>Vorschau · Die Hörprobe läuft unabhängig davon.</small>
        </div>
      </div>
    </section>
    <section class="steps wrap" aria-labelledby="steps-title">
      <h2 id="steps-title">Bis zum ersten Song.</h2>
      <ol>
        <li><h3>App laden</h3><p>Hol dir Groovify für Windows oder macOS als Installer oder ZIP.</p><a href="./" data-view="download">Zum Download ↗</a></li>
        <li><h3>Spotify verbinden</h3><p>Trage deine Client ID ein und melde dich mit Spotify Premium an.</p><a href="./" data-view="download" data-section="einrichtung">Zur Einrichtung ↗</a></li>
        <li><h3>Gerät wählen</h3><p>Steuere Spotify auf deinem Handy oder spiele Musik mit Soloist direkt in Groovify ab.</p><a href="https://github.com/mvriu5/groovify#play-music">Soloist einrichten ↗</a></li>
      </ol>
    </section>
    <section class="faq wrap" id="faq">
      <h2>Fragen?</h2>
      <div>
        <details><summary>Was brauche ich für Groovify?</summary><p>Spotify Premium und die Client ID deiner eigenen Spotify-App. Die <a href="./" data-view="download" data-section="einrichtung">Einrichtung</a> führt dich Schritt für Schritt durch die Anmeldung.</p></details>
        <details><summary>Kann ich direkt am Computer hören?</summary><p>Ja. Richte dafür einmalig <a href="https://github.com/mvriu5/groovify#play-music">Spotify Soloist</a> in Groovify ein. Alternativ steuerst du die Spotify-App auf deinem Computer, Handy oder Lautsprecher.</p></details>
        <details><summary>Was macht Groovify so schlank?</summary><p>Die Oberfläche ist in Rust mit GPUI geschrieben und läuft ohne eingebauten Browser. Groovify konzentriert sich ganz auf Songs, Alben und Playlists.</p></details>
        <details><summary>Sehe ich auch den letzten Song vom Handy?</summary><p>Ja, wenn Spotify ihn als aktuellen Titel oder im Hörverlauf meldet. Ohne aktive Wiedergabe zeigt Groovify den letzten bekannten Song mit Cover an. Drückst du dann auf Play, startet er von vorn.</p></details>
        <details><summary>Wo bleiben meine Daten?</summary><p>Deine Anmeldung liegt im macOS-Schlüsselbund oder in der Windows-Anmeldeinformationsverwaltung. Einstellungen, Listen, Cover und den zuletzt gehörten Titel speichert Groovify lokal in deinem Benutzerordner unter <code>.groovify</code>.</p></details>
      </div>
    </section>
    <div class="closing"><h2>Leg los.</h2><a class="btn" href="./" data-view="download">Groovify herunterladen ↓</a></div>
  </main>
`
export const downloads = `
<main id="download" hidden class="downloads wrap">
    <h1>Hol dir Groovify<span>.</span></h1>
    <p class="dl-lead">Du brauchst Spotify Premium und eine eigene Client ID. <a href="./" data-view="download" data-section="einrichtung">So geht’s</a></p>

    <div class="dl-options">
      <article class="dl-sleeve">
        <div class="dl-record" aria-hidden="true"></div>
        <svg width="40" height="40" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M17.3.6a5.6 5.6 0 0 1-4.9 5.8A5.5 5.5 0 0 1 17.3.6ZM21.4 17.3c-.9 2.4-2.8 6.1-5 6.1-1.6 0-2.2-1-4.1-1-1.8 0-2.7 1-4.1 1-2.3 0-5.8-5.2-5.8-10.2 0-4.1 2.5-6.6 5.6-6.6 1.7 0 3.2 1.1 4.2 1.1 1.1 0 2.8-1.3 4.7-1.2 1.7.1 3.4.8 4.5 2.4-3.8 2.3-3.6 6.9 0 8.4Z"/>
        </svg>
        <h2>macOS</h2>
        <p>Apple Silicon · ARM64</p>
        <a class="btn" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-macOS-ARM64.pkg" aria-label="macOS-Installer herunterladen (.pkg)">
          <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>
          Download .pkg
        </a>
        <a class="dl-zip" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-macOS-ARM64.zip" aria-label="macOS als ZIP herunterladen">Ohne Installer (.zip)</a>
      </article>
      <article class="dl-sleeve dl-windows">
        <div class="dl-record" aria-hidden="true"></div>
        <svg width="40" height="40" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
          <path d="M1 1h10.35v10.35H1zm11.65 0H23v10.35H12.65zM1 12.65h10.35V23H1zm11.65 0H23V23H12.65z"/>
        </svg>
        <h2>Windows</h2>
        <p>Intel oder AMD · x64</p>
        <a class="btn" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-Windows-X64-Setup.exe" aria-label="Windows-Installer herunterladen (.exe)">
          <svg width="19" height="19" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>
          Download .exe
        </a>
        <a class="dl-zip" href="https://github.com/mvriu5/groovify/releases/latest/download/Groovify-Windows-X64.zip" aria-label="Windows als ZIP herunterladen">Ohne Installer (.zip)</a>
      </article>
    </div>
    <div class="dl-meta">
      <span>Die Dateien haben keine verifizierte Herausgebersignatur. Beim ersten Öffnen kann daher eine Warnung erscheinen.</span>
      <a href="https://github.com/mvriu5/groovify/releases/latest/download/SHA256SUMS.txt">SHA-256-Prüfsummen</a>
      <a href="https://github.com/mvriu5/groovify/releases">Alle Versionen ↗</a>
    </div>

    <section class="dl-setup" id="einrichtung">
      <h2>Der erste Start<span>.</span></h2>
      <div>
        <details open>
          <summary>Deine Client ID erstellen</summary>
          <p>Erstelle im <a href="https://developer.spotify.com/dashboard" target="_blank" rel="noopener">Spotify Dashboard ↗</a> eine App mit aktivierter <strong>Web API</strong>. Trage diese Adresse als <strong>Redirect URI</strong> ein und speichere die App.</p>
          <div class="dl-uri">
            <code>http://127.0.0.1:8989/login</code>
            <button type="button" aria-live="polite" hidden>Kopieren</button>
          </div>
          <p>Die Client ID findest du in den Einstellungen deiner neuen App.</p>
        </details>
        <details>
          <summary>Spotify verbinden</summary>
          <p>Öffne Groovify und füge die Client ID ein. Wähle <strong>Verbinden</strong> und bestätige den Zugriff in deinem Browser mit deinem Spotify-Premium-Konto.</p>
        </details>
        <details>
          <summary>Wiedergabegerät wählen</summary>
          <p>Öffne Spotify auf deinem Handy oder Computer. Wähle das Gerät in Groovify unten rechts über das Gerätesymbol aus und starte einen Song.</p>
          <p>Du möchtest Musik direkt über Groovify hören? Folge der <a href="https://github.com/mvriu5/groovify#play-music">Anleitung für Spotify Soloist ↗</a>.</p>
        </details>
      </div>
    </section>
  </main>
`
export const footer = `
<footer class="wrap end">
    <a class="brand" href="./" data-view="home"><img src="${mark}" width="38" height="36" alt="">Groovify</a>
    <small>Unabhängiges Projekt ohne Verbindung zu Spotify.</small>
    <a href="./" data-view="download">Download</a>
    <a href="https://github.com/mvriu5/groovify">GitHub ↗</a>
  </footer>
`
