import { ExternalLink, Link2, Unlink } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { errorMessage, invoke, openExternal } from "../lib/ipc";
import { useApp } from "../lib/store";
import { Banner } from "./ui";

const field = { flex: 1, minWidth: 180, height: "1.95rem", fontSize: "0.8rem" } as const;

/** Relie Gmail en lecture seule, pour citer les mails importants le matin. */
export function GmailConnect() {
  const { fail, toast } = useApp();
  const [s, setS] = useState<{ linked: boolean; address: string } | null>(null);
  const [open, setOpen] = useState(false);
  const [address, setAddress] = useState("");
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const load = useCallback(() => invoke<{ linked: boolean; address: string } | null>("mails_state").then((r) => r && setS(r)).catch(() => {}), []);
  useEffect(() => {
    load();
  }, [load]);
  if (!s) return null;

  const link = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await invoke<{ count: number }>("mails_link", { address, password });
      setPassword("");
      setOpen(false);
      toast(r.count === 0 ? "Gmail est relié : aucun mail important en attente" : `Gmail est relié : ${r.count} mail${r.count > 1 ? "s" : ""} important${r.count > 1 ? "s" : ""} en attente`, "ok");
    } catch (e) {
      setError(errorMessage(e));
    } finally {
      setBusy(false);
      load();
    }
  };

  if (s.linked && !open)
    return (
      <div className="row" style={{ gap: 10 }}>
        <span className="badge ok live"><span className="dot" /> Relié</span>
        <span className="faint ellipsis" style={{ flex: 1, fontSize: "0.77rem" }}>{s.address}, en lecture seule. « J'ai des mails importants ? »</span>
        <button className="btn sm danger" onClick={() => invoke("mails_unlink").then(load).catch(fail)}><Unlink size={13} /> Délier</button>
      </div>
    );
  return (
    <div>
      <div className="row" style={{ gap: 10 }}>
        <span className="faint" style={{ flex: 1, fontSize: "0.77rem", lineHeight: 1.45 }}>Pour voir vos mails importants dans le point du matin : l'expéditeur et l'objet, rien d'autre.</span>
        {!open && <button className="btn sm" onClick={() => setOpen(true)}><Link2 size={13} /> Relier</button>}
      </div>
      {open && (
        <form style={{ marginTop: 12 }} onSubmit={(e) => { e.preventDefault(); link(); }}>
          <ol className="mode-steps" style={{ marginBottom: 12 }}>
            <li>
              La validation en deux étapes doit être active sur votre compte Google.{" "}
              <button type="button" className="link" onClick={() => openExternal("https://myaccount.google.com/signinoptions/twosv").catch(() => {})}>Vérifier <ExternalLink size={11} /></button>
            </li>
            <li>
              Créez un « mot de passe d'application » et nommez-le Pulse.{" "}
              <button type="button" className="link" onClick={() => openExternal("https://myaccount.google.com/apppasswords").catch(() => {})}>Ouvrir la page <ExternalLink size={11} /></button>
            </li>
            <li>Google affiche seize lettres : collez-les ici, avec votre adresse.</li>
          </ol>
          <div className="row" style={{ gap: 8, flexWrap: "wrap" }}>
            <input className="input" style={field} type="email" value={address} onChange={(e) => setAddress(e.target.value)} placeholder="Adresse Gmail" aria-label="Adresse Gmail" autoComplete="off" />
            <input className="input" style={field} type="password" value={password} onChange={(e) => setPassword(e.target.value)} placeholder="Seize lettres" aria-label="Mot de passe d'application" autoComplete="off" />
            <button type="button" className="btn sm ghost" onClick={() => { setOpen(false); setError(null); setPassword(""); }}>Annuler</button>
            <button className="btn sm primary" disabled={busy || !address.trim() || !password.trim()}>{busy ? "Vérification…" : "Relier"}</button>
          </div>
          {error && <div style={{ marginTop: 10 }}><Banner kind="err">{error}</Banner></div>}
          <div className="faint" style={{ fontSize: "0.77rem", lineHeight: 1.5, marginTop: 10 }}>
            Ce mot de passe ouvre toute la boîte : Pulse le range dans le coffre-fort de Windows et n'ouvre Gmail qu'en lecture seule. Vous pouvez l'annuler à tout moment sur cette même page de Google. Aucune IA ne voit vos mails.
          </div>
        </form>
      )}
    </div>
  );
}
