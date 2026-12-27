import { useEffect, useState } from "react";
import { Button, RumahlInput, RumahlSwitch } from "@rumahl/ui/components";
import { MobileNavBar } from "../../components/MobileNavBar";
import { useI18n } from "../../i18n";
import type { MessageKey } from "../../i18n/locales/en";
import { useOptionalShell } from "../../shell/ShellContext";
import { useShellPreferences } from "../../preferences/ShellPreferences";
import { resetPetPosition } from "./pet-position";
import { showToast } from "../../shell/toasts";
import {
  DEFAULT_PET,
  PET_ACCENT_COLORS,
  PET_ACCESSORIES,
  PET_BODY_COLORS,
  PET_BODY_HEX,
  PET_FACES,
  PET_FINISHES,
  PET_FUR_DENSITIES,
  PET_GLOWS,
  PET_PLACEMENTS,
  PET_SHAPES,
  PET_SIZES,
  randomPet,
  sanitizePetName,
  type PetConfig,
  type PetFace,
  type PetShape
} from "./pet-model";
import { PET_ACCENT_PREVIEWS, PET_ACCESSORY_PREVIEWS, PET_BODY_PREVIEWS } from "./pet-previews";
import { supportsWebGL } from "./pet-webgl";
import { deletePet, savePet, usePet } from "./pet-store";
import { saturatedHex } from "./pet-colors";
import { PetCanvas } from "./PetCanvas";
import "./pets.css";

function ShapeIcon({ shape }: { shape: PetShape }) {
  if (shape === "heart") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 21S3 14.8 3 8.9A4.9 4.9 0 0 1 12 6a4.9 4.9 0 0 1 9 2.9C21 14.8 12 21 12 21Z" fill="currentColor" /></svg>;
  if (shape === "dog") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4c4 0 7 3 7 7 2 1 2 6 0 8-1 1-2-1-3-3-1 3-2 4-4 4s-4-1-5-4c-1 2-2 4-3 3-2-2-2-7 0-8 0-4 3-7 8-7Z" fill="currentColor" /></svg>;
  if (shape === "cat") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M5 3l3 4h8l3-4 1 7c1 2 1 4 1 5 0 4-4 6-9 6s-9-2-9-6c0-1 0-3 1-5Z" fill="currentColor" /></svg>;
  if (shape === "cloud") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M7 19a4.6 4.6 0 0 1-.7-9.1A6.4 6.4 0 0 1 18.5 9a4.8 4.8 0 0 1 0 10Z" fill="currentColor" /></svg>;
  if (shape === "flower") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 2c2 0 3.4 1.4 3.6 3.2A3.7 3.7 0 0 1 20 9a3.6 3.6 0 0 1-1.9 3.2A3.7 3.7 0 0 1 15 19a3.6 3.6 0 0 1-3-1.5A3.6 3.6 0 0 1 9 19a3.7 3.7 0 0 1-3.1-6.8A3.6 3.6 0 0 1 4 9a3.7 3.7 0 0 1 4.4-3.8A3.7 3.7 0 0 1 12 2Z" fill="currentColor" /></svg>;
  if (shape === "frog") return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="7" cy="6" r="3.2" fill="currentColor" /><circle cx="17" cy="6" r="3.2" fill="currentColor" /><path d="M4 18a8 8 0 0 1 16 0Z" fill="currentColor" /></svg>;
  if (shape === "triangle") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 3 22 20H2Z" fill="currentColor" strokeLinejoin="round" /></svg>;
  if (shape === "capsule") return <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="2" y="7" width="20" height="10" rx="5" fill="currentColor" /></svg>;
  if (shape === "butterfly") return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="8" cy="8" r="4.5" fill="currentColor" /><circle cx="16" cy="8" r="4.5" fill="currentColor" /><circle cx="8" cy="16" r="4.5" fill="currentColor" /><circle cx="16" cy="16" r="4.5" fill="currentColor" /></svg>;
  if (shape === "scalloped") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 1.5c2 0 3.3 1.4 3.6 3.2 1.6-.4 3.2.4 3.8 1.9.7 1.5.2 3.2-1 4.2 1.2 1 1.7 2.7 1 4.2-.6 1.5-2.2 2.3-3.8 1.9-.3 1.8-1.6 3.2-3.6 3.2s-3.3-1.4-3.6-3.2c-1.6.4-3.2-.4-3.8-1.9-.7-1.5-.2-3.2 1-4.2-1.2-1-1.7-2.7-1-4.2.6-1.5 2.2-2.3 3.8-1.9C8.7 2.9 10 1.5 12 1.5Z" fill="currentColor" /></svg>;
  if (shape === "diamond") return <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="5" y="5" width="14" height="14" rx="3" transform="rotate(45 12 12)" fill="currentColor" /></svg>;
  return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9" fill="currentColor" /></svg>;
}

function FaceIcon({ face }: { face: PetFace }) {
  if (face === "happy") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 13q4-6 8 0M12 13q4-6 8 0" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /></svg>;
  if (face === "sleepy") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 12h6M14 12h6" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /></svg>;
  if (face === "wink") return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="8" cy="12" r="2.2" fill="currentColor" /><path d="M14 13q3-4 6 0" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /></svg>;
  if (face === "surprised") return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="8" cy="10" r="3" fill="none" stroke="currentColor" strokeWidth="1.8" /><circle cx="16" cy="10" r="3" fill="none" stroke="currentColor" strokeWidth="1.8" /><circle cx="8" cy="10" r="1.2" fill="currentColor" /><circle cx="16" cy="10" r="1.2" fill="currentColor" /><ellipse cx="12" cy="18" rx="2" ry="2.6" fill="none" stroke="currentColor" strokeWidth="1.8" /></svg>;
  if (face === "love") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M8 6.5c1.4-1.7 3.6-.6 3.6 1S8 12 8 12 5 8.8 5 7.2s1.6-2.4 3-.7Z" fill="currentColor" /><path d="M16 6.5c1.4-1.7 3.6-.6 3.6 1S16 12 16 12s-3-3.2-3-4.8 1.6-2.4 3-.7Z" fill="currentColor" /></svg>;
  if (face === "silly") return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="8" cy="10" r="2.2" fill="currentColor" /><path d="M14 11q3-4 6 0" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /><path d="M10 15q2 3 4 0 1 4-2 4t-2-4Z" fill="currentColor" /></svg>;
  if (face === "grumpy") return <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 8l7 2M20 8l-7 2" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" /><circle cx="8" cy="14" r="2.2" fill="currentColor" /><circle cx="16" cy="14" r="2.2" fill="currentColor" /></svg>;
  return <svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="8" cy="12" r="2.4" fill="currentColor" /><circle cx="16" cy="12" r="2.4" fill="currentColor" /></svg>;
}

function PlacementIcon({ placement }: { placement: PetConfig["placement"] }) {
  if (placement === "launcher") return <svg viewBox="0 0 24 24" aria-hidden="true"><g fill="currentColor"><rect x="3" y="3" width="5" height="5" rx="1.5" /><rect x="9.5" y="3" width="5" height="5" rx="1.5" /><rect x="16" y="3" width="5" height="5" rx="1.5" /><rect x="3" y="9.5" width="5" height="5" rx="1.5" /><rect x="9.5" y="9.5" width="5" height="5" rx="1.5" /><rect x="16" y="9.5" width="5" height="5" rx="1.5" /><rect x="3" y="16" width="5" height="5" rx="1.5" /><rect x="9.5" y="16" width="5" height="5" rx="1.5" /><rect x="16" y="16" width="5" height="5" rx="1.5" /></g></svg>;
  if (placement === "both") return <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="2.5" y="4" width="13" height="9" rx="1.6" fill="none" stroke="currentColor" strokeWidth="1.7" /><path d="M6.5 16.5h5M9 13v3.5" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" /><g fill="currentColor"><rect x="16" y="12" width="2.6" height="2.6" rx=".8" /><rect x="19.2" y="12" width="2.6" height="2.6" rx=".8" /><rect x="16" y="15.2" width="2.6" height="2.6" rx=".8" /><rect x="19.2" y="15.2" width="2.6" height="2.6" rx=".8" /></g></svg>;
  return <svg viewBox="0 0 24 24" aria-hidden="true"><rect x="2.5" y="4.5" width="19" height="12" rx="2" fill="none" stroke="currentColor" strokeWidth="1.8" /><path d="M9 20h6M12 16.5V20" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" /></svg>;
}

function ChoiceButton({ active, onClick, children }: { active: boolean; onClick: () => void; children: React.ReactNode }) {
  return (
    <button type="button" className="pets-option" aria-pressed={active} onClick={onClick}>
      {children}
    </button>
  );
}

export function PetsApp() {
  const { t } = useI18n();
  const mobile = useOptionalShell()?.mode === "mobile";
  const { preferences } = useShellPreferences();
  const owner = preferences?.ownerId ?? null;
  const saved = usePet(owner);
  const [draft, setDraft] = useState<PetConfig>(saved ?? DEFAULT_PET);
  const [dirty, setDirty] = useState(false);
  const [canUse3D, setCanUse3D] = useState(false);

  useEffect(() => {
    setCanUse3D(supportsWebGL());
  }, []);

  useEffect(() => {
    // Never discard edits the user has not saved just because another part of
    // the shell updated the stored companion (e.g. the quiet toggle).
    if (dirty) return;
    setDraft(saved ?? DEFAULT_PET);
  }, [saved, dirty]);

  const label = (key: string) => t(key as MessageKey);
  const update = (patch: Partial<PetConfig>) => {
    setDraft((current) => ({ ...current, ...patch }));
    setDirty(true);
  };
  const cleanName = sanitizePetName(draft.name);
  const canSave = owner !== null && cleanName.length > 0;

  const fail = () => showToast({ title: t("pets.saveFailed"), message: t("pets.saveFailedHelp"), variant: "error" });

  const save = () => {
    if (!owner || !canSave) return;
    const next = { ...draft, name: cleanName };
    if (!savePet(owner, next)) return fail();
    setDraft(next);
    setDirty(false);
    showToast({ title: t("pets.saved"), message: next.name });
  };

  const remove = () => {
    if (!owner) return;
    deletePet(owner);
    resetPetPosition(owner);
    setDraft(DEFAULT_PET);
    setDirty(false);
    showToast({ title: t("pets.removed"), message: t("pets.removedHelp") });
  };

  const shuffle = () => {
    setDraft((current) => ({
      ...randomPet(),
      name: current.name,
      size: current.size,
      placement: current.placement,
      renderer: current.renderer,
      quiet: current.quiet
    }));
    setDirty(true);
  };

  return (
    <section className="pets-app" aria-labelledby="pets-heading">
      {mobile ? <MobileNavBar title={t("pets.title")} /> : null}
      <header className="pets-head">
        <div className="pets-copy">
          <p className="pets-kicker">{t("pets.kicker")}</p>
          <h1 id="pets-heading">{t("pets.heading")}</h1>
          <p className="pets-lead">{t("pets.help")}</p>
        </div>
        <div className="pets-actions">
          <Button size="sm" variant="ghost" onClick={shuffle}>{t("pets.shuffle")}</Button>
          {saved ? <Button size="sm" variant="ghost" onClick={remove}>{t("pets.deletePet")}</Button> : null}
          <Button size="sm" variant="primary" onClick={save} disabled={!canSave}>
            {saved ? t("pets.save") : t("pets.create")}
          </Button>
        </div>
      </header>

      <div className="pets-layout">
        <section className="pets-preview" aria-label={t("pets.preview")}>
          <div
            className={`pets-stage pet-body-color-${draft.bodyColor} pet-accent-color-${draft.accentColor}`}
            data-shape={draft.shape}
            style={{
              "--pet-body": draft.vivid ? saturatedHex(PET_BODY_HEX[draft.bodyColor]) : PET_BODY_HEX[draft.bodyColor]
            } as React.CSSProperties}
          >
            <PetCanvas pet={draft} size="preview" rotateOnDrag />
          </div>
          <div className="pets-preview__caption">
            <strong>{draft.name || t("pets.namePlaceholder")}</strong>
            <span>
              {label(`pets.shape.${draft.shape}`)} · {label(`pets.finish.${draft.finish}`)} · {label(`pets.face.${draft.face}`)}
            </span>
          </div>
          <p className="pets-preview__hint">{t("pets.dragToRotate")}</p>
          <p className="pets-preview__status" role="status" aria-live="polite">
            {!owner ? t("pets.noOwner") : dirty ? t("pets.unsaved") : saved ? t("pets.active") : t("pets.none")}
          </p>
        </section>

        <section
          className={`pets-controls pet-body-color-${draft.bodyColor} pet-accent-color-${draft.accentColor}`}
          aria-label={t("pets.customise")}
        >
          <label className="pets-field pets-field--wide">
            <span>{t("pets.name")}</span>
            <RumahlInput
              value={draft.name}
              maxLength={24}
              placeholder={t("pets.namePlaceholder")}
              aria-label={t("pets.name")}
              onChange={(event) => update({ name: event.target.value })}
            />
          </label>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.shape")}</legend>
            <div className="pets-options pets-options--shape">
              {PET_SHAPES.map((shape) => (
                <ChoiceButton key={shape} active={draft.shape === shape} onClick={() => update({ shape })}>
                  <ShapeIcon shape={shape} />
                  <span>{label(`pets.shape.${shape}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.face")}</legend>
            <div className="pets-options pets-options--face">
              {PET_FACES.map((face) => (
                <ChoiceButton key={face} active={draft.face === face} onClick={() => update({ face })}>
                  <FaceIcon face={face} />
                  <span>{label(`pets.face.${face}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.bodyColor")}</legend>
            <div className="pets-image-choices" role="group" aria-label={t("pets.bodyColor")}>
              {PET_BODY_COLORS.map((color) => (
                <button
                  key={color}
                  type="button"
                  className="pets-image-choice"
                  aria-label={label(`pets.color.${color}`)}
                  aria-pressed={draft.bodyColor === color}
                  title={label(`pets.color.${color}`)}
                  onClick={() => update({ bodyColor: color })}
                >
                  <img src={PET_BODY_PREVIEWS[color]} alt="" width={124} height={124} decoding="async" draggable={false} />
                  <span>{label(`pets.color.${color}`)}</span>
                </button>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.accentColor")}</legend>
            <div className="pets-image-choices" role="group" aria-label={t("pets.accentColor")}>
              {PET_ACCENT_COLORS.map((color) => (
                <button
                  key={color}
                  type="button"
                  className="pets-image-choice"
                  aria-label={label(`pets.color.${color}`)}
                  aria-pressed={draft.accentColor === color}
                  title={label(`pets.color.${color}`)}
                  onClick={() => update({ accentColor: color })}
                >
                  <img src={PET_ACCENT_PREVIEWS[color]} alt="" width={124} height={124} decoding="async" draggable={false} />
                  <span>{label(`pets.color.${color}`)}</span>
                </button>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field">
            <legend>{t("pets.finish")}</legend>
            <div className="pets-options pets-options--three">
              {PET_FINISHES.map((finish) => (
                <ChoiceButton key={finish} active={draft.finish === finish} onClick={() => update({ finish })}>
                  <span className="pets-viz pets-viz--finish" data-value={finish} aria-hidden="true" />
                  <span>{label(`pets.finish.${finish}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          {draft.finish !== "glossy" ? (
            <fieldset className="pets-field">
              <legend>{t("pets.furDensity")}</legend>
              <div className="pets-options pets-options--three">
                {PET_FUR_DENSITIES.map((density) => (
                  <ChoiceButton key={density} active={draft.furDensity === density} onClick={() => update({ furDensity: density })}>
                    <span className="pets-viz pets-viz--fur" data-value={density} aria-hidden="true" />
                    <span>{label(`pets.furDensity.${density}`)}</span>
                  </ChoiceButton>
                ))}
              </div>
            </fieldset>
          ) : null}

          <fieldset className="pets-field">
            <legend>{t("pets.glow")}</legend>
            <div className="pets-options pets-options--three">
              {PET_GLOWS.map((glow) => (
                <ChoiceButton key={glow} active={draft.glow === glow} onClick={() => update({ glow })}>
                  <span className="pets-viz pets-viz--glow" data-value={glow} aria-hidden="true" />
                  <span>{label(`pets.glow.${glow}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field">
            <legend>{t("pets.size")}</legend>
            <div className="pets-options pets-options--three">
              {PET_SIZES.map((size) => (
                <ChoiceButton key={size} active={draft.size === size} onClick={() => update({ size })}>
                  <span className="pets-viz pets-viz--size" data-value={size} aria-hidden="true" />
                  <span>{label(`pets.size.${size}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.accessory")}</legend>
            <div className="pets-image-choices" role="group" aria-label={t("pets.accessory")}>
              {PET_ACCESSORIES.map((accessory) => (
                <button
                  key={accessory}
                  type="button"
                  className="pets-image-choice"
                  aria-label={label(`pets.accessory.${accessory}`)}
                  aria-pressed={draft.accessory === accessory}
                  title={label(`pets.accessory.${accessory}`)}
                  onClick={() => update({ accessory })}
                >
                  <img src={PET_ACCESSORY_PREVIEWS[accessory]} alt="" width={124} height={124} decoding="async" draggable={false} />
                  <span>{label(`pets.accessory.${accessory}`)}</span>
                </button>
              ))}
            </div>
          </fieldset>

          <fieldset className="pets-field pets-field--wide">
            <legend>{t("pets.placement")}</legend>
            <div className="pets-options pets-options--three">
              {PET_PLACEMENTS.map((placement) => (
                <ChoiceButton key={placement} active={draft.placement === placement} onClick={() => update({ placement })}>
                  <span className="pets-viz" aria-hidden="true"><PlacementIcon placement={placement} /></span>
                  <span>{label(`pets.placement.${placement}`)}</span>
                </ChoiceButton>
              ))}
            </div>
          </fieldset>

          <div className="pets-field pets-field--wide pets-field--switch">
            <span>
              {t("pets.vivid")}
              <small>{t("pets.vividHelp")}</small>
            </span>
            <RumahlSwitch
              label={t("pets.vivid")}
              checked={draft.vivid}
              onChange={(event) => update({ vivid: event.target.checked })}
            />
          </div>

          <div className="pets-field pets-field--wide pets-field--switch">
            <span>
              {t("pets.quietMode")}
              <small>{t("pets.quietModeHelp")}</small>
            </span>
            <RumahlSwitch
              label={t("pets.quietMode")}
              checked={draft.quiet}
              onChange={(event) => update({ quiet: event.target.checked })}
            />
          </div>

          {canUse3D ? (
            <div className="pets-field pets-field--wide pets-field--switch">
              <span>
                {t("pets.flatMode")}
                <small>{t("pets.flatModeHelp")}</small>
              </span>
              <RumahlSwitch
                label={t("pets.flatMode")}
                checked={draft.renderer === "2d"}
                onChange={(event) => update({ renderer: event.target.checked ? "2d" : "3d" })}
              />
            </div>
          ) : null}
        </section>
      </div>
    </section>
  );
}
