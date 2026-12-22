import { createContext, useContext, useEffect, useState } from "react";
import { Button, DefaultAvatar, RumahlAvatarChange, RumahlInput, RumahlModal, RumahlSelect } from "@rumahl/ui/components";
import { ExplorerDialog, PICKER_PICTURE_EXTENSIONS } from "../apps/files/ExplorerDialog";
import { useShell } from "../shell/ShellContext";
import type { Item } from "../apps/files/types";
import { useI18n } from "../i18n";
import type { ShellLiveSource } from "../live-updates";

const endpoint = "/api/v1/shell/profile";
export interface ProfileData {
  ownerId: string;
  displayName: string;
  locale: string;
  avatar: string;
}

export function validProfile(value: unknown): value is ProfileData {
  if (!value || typeof value !== "object") return false;
  const data = value as Partial<ProfileData>;
  return typeof data.ownerId === "string" && !!data.ownerId && typeof data.displayName === "string" &&
    !!data.displayName.trim() && Array.from(data.displayName).length <= 128 &&
    !Array.from(data.displayName).some(ch => ch.charCodeAt(0) < 32 || (ch.charCodeAt(0) >= 127 && ch.charCodeAt(0) <= 159)) &&
    (data.locale === "de-DE" || data.locale === "en-US") &&
    typeof data.avatar === "string" && data.avatar.length <= 131072 &&
    (!data.avatar || /^iVBORw0KGgo[A-Za-z0-9+/]+=*$/.test(data.avatar));
}

export function useAccountProfile(live: ShellLiveSource | undefined, defaultLocale: string) {
  const [profile, setProfile] = useState<ProfileData | null>(null);
  const [editing, setEditing] = useState<"profile" | "picture" | null>(null);
  const [failed, setFailed] = useState(false);
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    if (!live) return;
    const controller = new AbortController();
    async function read() {
      const response = await live!.request(endpoint, { cache: "no-store", credentials: "same-origin", signal: controller.signal });
      if (!response.ok) throw new Error();
      const data = await response.json();
      if (data?.locale === null) data.locale = defaultLocale.startsWith("de") ? "de-DE" : "en-US";
      if (!validProfile(data)) throw new Error();
      if (!controller.signal.aborted) setProfile(data);
    }
    void read().catch(() => { if (!controller.signal.aborted) setFailed(true); });
    return () => controller.abort();
  }, [live, defaultLocale, retry]);
  return {
    profile, editing, failed, canEdit: !!profile,
    edit: () => setEditing("profile"),
    changePicture: () => setEditing("picture"),
    close: () => setEditing(null),
    retry: () => { setFailed(false); setRetry(current => current + 1); },
    save: async (next: ProfileData) => {
      if (!live || !validProfile(next) || profile?.ownerId !== next.ownerId) throw new Error();
      const response = await live.request(endpoint, {
        method: "PUT", credentials: "same-origin", cache: "no-store",
        headers: { "Content-Type": "application/json" }, body: JSON.stringify(next)
      });
      if (!response.ok) throw new Error();
      setProfile(next);
      setEditing(null);
    }
  };
}

export const AccountContext = createContext<ReturnType<typeof useAccountProfile> | null>(null);
export function useAccount() { return useContext(AccountContext); }

export function ProfileImage() {
  const avatar = useAccount()?.profile?.avatar;
  const [failed, setFailed] = useState<string>();
  return avatar && failed !== avatar
    ? <img className="account-picture" src={"data:image/png;base64," + avatar} alt="" draggable={false} onError={() => setFailed(avatar)} />
    : <DefaultAvatar />;
}

const maxPictureBytes = 5 * 1024 * 1024;
async function thumbnail(file: Blob) {
  if (!file.size || file.size > maxPictureBytes) throw new Error();
  // The personal store returns octet-stream. Check the actual image format before decoding.
  const bytes = new Uint8Array(await file.slice(0, 12).arrayBuffer());
  const signature = String.fromCharCode(...bytes);
  if (!signature.startsWith("\x89PNG\r\n\x1a\n") && !signature.startsWith("\xff\xd8\xff") &&
      !(signature.startsWith("RIFF") && signature.endsWith("WEBP"))) throw new Error();
  const bitmap = await createImageBitmap(file);
  try {
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 128;
    const ctx = canvas.getContext("2d");
    if (!ctx) throw new Error();
    const side = Math.min(bitmap.width, bitmap.height);
    ctx.drawImage(bitmap, (bitmap.width - side) / 2, (bitmap.height - side) / 2, side, side, 0, 0, 128, 128);
    return canvas.toDataURL("image/png").split(",")[1]!;
  } finally { bitmap.close(); }
}

export function ProfileEditor() {
  const account = useAccount();
  if (!account?.editing || !account.profile) return null;
  return <ProfileForm initial={account.profile} account={account} />;
}

function ProfileForm({ account, initial }: { account: ReturnType<typeof useAccountProfile>; initial: ProfileData }) {
  const { t } = useI18n();
  const [name, setName] = useState(initial.displayName);
  const [locale, setLocale] = useState(initial.locale);
  const { live } = useShell();
  const [avatar, setAvatar] = useState(initial.avatar);
  const [reading, setReading] = useState(false);
  const [pictureError, setPictureError] = useState<string>();
  const [returnToEditor, setReturnToEditor] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState(false);
  const valid = validProfile({ ...initial, displayName: name.trim(), locale });
  const changed = name.trim() !== initial.displayName || locale !== initial.locale || avatar !== initial.avatar;
  async function choose(source: Item | File, upload?: () => Promise<boolean>) {
    if (reading || !live) return;
    setReading(true);
    setPictureError(undefined);
    try {
      if (source.size > maxPictureBytes) throw new Error();
      let blob: Blob;
      if ("key" in source) {
        const response = await live.request(`/api/v1/files/content?id=${encodeURIComponent(source.key)}`,
          { credentials: "same-origin", cache: "no-store" });
        if (!response.ok) { setPictureError(t("files.unavailable")); return; }
        blob = await response.blob();
      } else blob = source;
      const picture = await thumbnail(blob);
      if (upload && !await upload()) return;
      setAvatar(picture);
      account.edit();
    } catch { setPictureError(t("profile.imageError")); }
    finally { setReading(false); }
  }
  async function save() {
    if (!valid || !changed || saving) return;
    setSaving(true);
    setError(false);
    try {
      await account.save({ ...initial, displayName: name.trim(), locale, avatar });
    } catch { setSaving(false); setError(true); }
  }
  if (account.editing === "picture") return <ExplorerDialog mode="open" title={t("profile.changeAvatar")}
    application={t("settings.account")} busy={reading} error={pictureError}
    filter={{ label: t("files.filter.images"), extensions: PICKER_PICTURE_EXTENSIONS }}
    onClose={returnToEditor ? account.edit : account.close} onOpen={item => void choose(item)}
    pictureUpload={(file, upload) => void choose(file, upload)} />;
  return <RumahlModal open title={t("profile.edit")} application={t("settings.account")} closeLabel={t("files.cancel")}
    className="profile-editor" onClose={() => { if (!saving) account.close(); }}
    actions={<>
      <Button disabled={saving} onClick={account.close}>{t("files.cancel")}</Button>
      <Button variant="primary" disabled={!valid || !changed || saving} onClick={() => void save()}>{t("files.save")}</Button>
    </>}>
    <RumahlAvatarChange name={name || initial.displayName} src={avatar ? "data:image/png;base64," + avatar : undefined}
      disabled={saving} onChange={() => setAvatar("")} onChoose={() => {
        setReturnToEditor(true);
        setPictureError(undefined);
        account.changePicture();
      }} />
    <label>{t("settings.account.displayName")}
      <RumahlInput data-autofocus value={name} disabled={saving} maxLength={128}
        onChange={event => setName(event.target.value)} onKeyDown={event => { if (event.key === "Enter" && !event.nativeEvent.isComposing) void save(); }} />
    </label>
    <div className="profile-language">
      {t("settings.account.locale")}
      <RumahlSelect label={t("settings.account.locale")} value={locale} onChange={setLocale} disabled={saving}
        options={[{ value: "de-DE", label: "Deutsch" }, { value: "en-US", label: "English" }]} />
    </div>
    {error ? <p role="alert">{t("profile.failed")}</p> : null}
  </RumahlModal>;
}
