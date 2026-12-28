import { FileText, FolderOpen, FolderPlus, Monitor, RefreshCw, Trash2, Volume2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { invoke, listen, pickFolder } from "../lib/ipc";
import { useApp } from "../lib/store";
import type { DocumentsState } from "../lib/types";
import { Row } from "./JarvisSettings";
import { CardTitle, Empty, Glass, Switch } from "./ui";

const count = (n: number) => (n === 0 ? "aucun document lu" : n === 1 ? "1 document lu" : `${n.toLocaleString("fr-FR")} documents lus`);

/** Les documents que Jarvis peut lire, et le droit de regarder l'écran. */
export function DocumentsSettings() {
  const { fail, toast } = useApp();
  const [s, setS] = useState<DocumentsState | null>(null);
  const [more, setMore] = useState(false);
  const load = useCallback(() => invoke<DocumentsState | null>("documents_state").then((r) => r && setS(r)).catch(() => {}), []);
  useEffect(() => {
    load();
    const off = listen<string>("jarvis://changed", (t) => t === "documents" && load());
    return () => void off.then((f) => f());
  }, [load]);
  const reading = !!s && s.left > 0;
  // Pendant une lecture, le compte avance.
  useEffect(() => {
    if (!reading) return;
    const id = window.setInterval(load, 1500);
    return () => window.clearInterval(id);
  }, [reading, load]);
  if (!s) return null;

  const run = async (cmd: string, args: Record<string, unknown>, done?: string) => {
    try {
      await invoke(cmd, args);
      if (done) toast(done, "ok");
      await load();
    } catch (e) {
      fail(e);
    }
  };
  const add = async () => {
    const path = await pickFolder();
    if (path) await run("documents_add", { path }, "Jarvis va lire ce dossier");
  };
  const configure = (patch: Partial<Pick<DocumentsState, "aloud" | "screen">>) => {
    const next = { ...s, ...patch };
    setS(next);
    run("documents_configure", { aloud: next.aloud, screen: next.screen });
  };

  return (
    <>
      <Glass>
        <CardTitle icon={<FileText size={15} />}>Dossiers que Jarvis peut lire</CardTitle>
        {s.folders.length === 0 && (
          <Empty icon={<FolderOpen size={22} />} title="Aucun dossier choisi">
            Choisissez-en un, puis demandez : « que dit mon contrat sur la résiliation ? » Pour un seul fichier, déposez-le sur sa barre.
          </Empty>
        )}
        {s.folders.map((f) => (
          <Row key={f.path} label={f.path.split(/[\\/]/).filter(Boolean).at(-1) ?? f.path} hint={`${f.path} · ${f.present ? count(f.count) : "introuvable pour l'instant"}`}>
            <button className="btn ghost sm icon-btn" aria-label={`Retirer ${f.path}`} title="Retirer, et oublier ce qu'il y a lu" onClick={() => run("documents_remove", { path: f.path }, "Dossier retiré, son contenu est oublié")}><Trash2 size={14} /></button>
          </Row>
        ))}
        <div className="row" style={{ gap: 8, marginTop: 14 }}>
          <button className="btn sm primary" onClick={add}><FolderPlus size={13} /> Choisir un dossier</button>
          {s.folders.length > 0 && <button className="btn sm ghost" disabled={reading} onClick={() => run("documents_refresh", {})}><RefreshCw size={13} /> Relire</button>}
          <span className="faint num" style={{ fontSize: "0.77rem", marginLeft: "auto" }}>
            {reading ? `Encore ${s.left.toLocaleString("fr-FR")} à lire…` : s.folders.length > 0 ? count(s.total) : ""}
          </span>
        </div>
        {s.full && <div className="faint" style={{ fontSize: "0.77rem", marginTop: 8 }}>C'est beaucoup : il s'arrête à 4 000 fichiers. Un dossier plus précis marchera mieux.</div>}
        {s.unreadable.length > 0 && (
          <div style={{ marginTop: 10 }}>
            <button className="link" style={{ fontSize: "0.77rem" }} onClick={() => setMore(!more)}>{s.unreadable.length === 1 ? "1 fichier sans texte lisible" : `${s.unreadable.length} fichiers sans texte lisible`}</button>
            {more && s.unreadable.map((u) => <div key={u.name} className="faint" style={{ fontSize: "0.77rem", lineHeight: 1.6 }}>{u.name} : {u.why === "vide" ? "aucun texte" : u.why}</div>)}
          </div>
        )}
        <div className="faint" style={{ fontSize: "0.77rem", lineHeight: 1.5, marginTop: 12 }}>
          PDF, Word et textes. Le texte lu reste sur ce PC, dans l'index de Pulse, et s'efface avec le dossier. Jamais de lecture pendant un jeu, ni de fichier resté en ligne dans OneDrive.
        </div>
      </Glass>
      <Glass delay={0.03}>
        <CardTitle icon={<Monitor size={15} />}>L'écran</CardTitle>
        <Row label="Regarder l'écran quand je le demande" hint="« Regarde mon écran, c'est quoi cette erreur ? » Un liseré blanc montre ce qu'il voit, et l'image est effacée aussitôt. Jamais pendant un jeu">
          <Switch on={s.screen} onChange={(screen) => configure({ screen })} label="Regarder l'écran quand je le demande" />
        </Row>
      </Glass>
      <Glass delay={0.06}>
        <CardTitle icon={<Volume2 size={15} />}>À voix haute</CardTitle>
        <Row label="Lire mes documents, mon écran et mes mails" hint="Sa voix passe par ElevenLabs : ce qu'il lirait y serait envoyé. Coupé, il dit seulement « c'est à l'écran »">
          <Switch on={s.aloud} onChange={(aloud) => configure({ aloud })} label="Lire à voix haute mes documents, mon écran et mes mails" />
        </Row>
      </Glass>
    </>
  );
}
