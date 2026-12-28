import { BellRing, Sunrise } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { invoke, listen } from "../lib/ipc";
import { useApp } from "../lib/store";
import { Row } from "./JarvisSettings";
import { CardTitle, Glass, Switch } from "./ui";

interface Config {
  enabled: boolean;
  morning: boolean;
  heat: boolean;
  disk: boolean;
  mails: boolean;
}

/** Ce que Jarvis dit de lui-même. Le premier interrupteur coupe tout. */
export function Initiatives() {
  const { fail } = useApp();
  const [c, setC] = useState<Config | null>(null);
  const [busy, setBusy] = useState(false);
  const [gmail, setGmail] = useState(false);
  const load = useCallback(() => invoke<Config | null>("initiatives_config").then((r) => r && setC(r)).catch(() => {}), []);
  useEffect(() => {
    load();
    invoke<{ linked: boolean } | null>("mails_state").then((r) => setGmail(!!r?.linked)).catch(() => {});
    const off = listen<string>("jarvis://changed", (t) => t === "initiatives" && load());
    return () => void off.then((f) => f());
  }, [load]);
  if (!c) return null;
  const change = async (patch: Partial<Config>) => {
    const value = { ...c, ...patch };
    setC(value);
    await invoke("initiatives_configure", { value }).catch(fail);
  };
  return (
    <Glass delay={0.03}>
      <CardTitle icon={<BellRing size={15} />}>Initiatives</CardTitle>
      <Row label="Laisser Jarvis prendre la parole" hint="Toujours par écrit, avec un bouton pour l'écouter. Jamais pendant un jeu ni un film. Ou dites « arrête de me prévenir »">
        <Switch on={c.enabled} onChange={(enabled) => change({ enabled })} label="Laisser Jarvis prendre la parole" />
      </Row>
      {c.enabled && (
        <>
          <Row label="Le point du matin" hint="Une fois par jour, avant midi : météo, ce que vous avez prévu, état du PC">
            <div className="row" style={{ gap: 10 }}>
              <button className="btn ghost sm" disabled={busy} onClick={() => { setBusy(true); invoke("initiatives_try").catch(fail).finally(() => setBusy(false)); }}><Sunrise size={13} /> Voir</button>
              <Switch on={c.morning} onChange={(morning) => change({ morning })} label="Le point du matin" />
            </div>
          </Row>
          {c.morning && (
            <Row label="Avec mes mails importants" hint={gmail ? "L'expéditeur et l'objet, seulement affichés" : "Reliez d'abord Gmail dans Connexions"}>
              <Switch on={c.mails && gmail} onChange={(mails) => gmail && change({ mails })} label="Avec mes mails importants" />
            </Row>
          )}
          <Row label="Si la carte graphique chauffe" hint="Au-dessus de 85 °C sans jouer, ou après une partie où elle a dépassé 90 °C">
            <Switch on={c.heat} onChange={(heat) => change({ heat })} label="Si la carte graphique chauffe" />
          </Row>
          <Row label="Si un disque se remplit" hint="Moins de 8 % de libre. Une fois tous les quatre jours au plus">
            <Switch on={c.disk} onChange={(disk) => change({ disk })} label="Si un disque se remplit" />
          </Row>
        </>
      )}
    </Glass>
  );
}
