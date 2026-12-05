import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { useNavigate } from "react-router";
import { useI18n } from "../../i18n";
import type { MessageKey } from "../../i18n/locales/en";
import { useDisabledApps } from "../../preferences/disabled-apps";
import { useShellPreferences } from "../../preferences/ShellPreferences";
import { useShell } from "../../shell/ShellContext";
import { DEFAULT_PET_POSITION, clampPetPosition, getPetPosition, savePetPosition } from "./pet-position";
import { updatePet, usePet } from "./pet-store";
import { PetCanvas } from "./PetCanvas";
import { PetEffects } from "./PetEffects";
import { PET_ACTION_IDS, type PetBuiltinAction, type PetExtensionIcon } from "./pet-actions";
import {
  invokePetAction,
  publishPetInteraction,
  publishPetState,
  subscribePetCommands,
  usePetActions
} from "./pet-extensions";
import type { PetFace } from "./pet-model";
import {
  BubbleIcon,
  CookieIcon,
  EditIcon,
  EyeIcon,
  HeartIcon,
  LotusIcon,
  MoonIcon,
  MusicIcon,
  OrbitIcon,
  PawIcon,
  PulseIcon,
  QuietIcon,
  SingIcon,
  SparkIcon,
  StretchIcon,
  TalkIcon,
  WaveIcon,
  type IconComponent
} from "./PetIcons";
import "./pets.css";

type ReactionKind = PetBuiltinAction | "custom";

/** Activities that stay active until the same action is clicked again. */
const SUSTAINED_ACTIONS: ReadonlySet<ReactionKind> = new Set(["nap", "meditate", "dance", "sing", "talk"]);

const STOP_LABELS: Partial<Record<PetBuiltinAction, MessageKey>> = {
  nap: "pets.action.wake",
  meditate: "pets.action.stopMeditate",
  dance: "pets.action.stopDance",
  sing: "pets.action.stopSing",
  talk: "pets.action.stopTalk"
};

const REACTION_LINES: Partial<Record<PetBuiltinAction, readonly MessageKey[]>> = {
  pet: ["pets.reaction.pet1", "pets.reaction.pet2", "pets.reaction.pet3"],
  play: ["pets.reaction.play1", "pets.reaction.play2", "pets.reaction.play3"],
  feed: ["pets.reaction.feed1", "pets.reaction.feed2", "pets.reaction.feed3"],
  nap: ["pets.reaction.nap1", "pets.reaction.nap2", "pets.reaction.nap3"],
  dance: ["pets.reaction.dance1", "pets.reaction.dance2", "pets.reaction.dance3"],
  talk: ["pets.reaction.talk1", "pets.reaction.talk2", "pets.reaction.talk3"],
  bath: ["pets.reaction.bath1", "pets.reaction.bath2", "pets.reaction.bath3"],
  boop: ["pets.reaction.boop1", "pets.reaction.boop2", "pets.reaction.boop3"],
  spin: ["pets.reaction.spin1", "pets.reaction.spin2", "pets.reaction.spin3"],
  stretch: ["pets.reaction.stretch1", "pets.reaction.stretch2", "pets.reaction.stretch3"],
  sing: ["pets.reaction.sing1", "pets.reaction.sing2", "pets.reaction.sing3"],
  peek: ["pets.reaction.peek1", "pets.reaction.peek2", "pets.reaction.peek3"],
  meditate: ["pets.reaction.meditate1", "pets.reaction.meditate2", "pets.reaction.meditate3"]
};

const ACTION_ICONS: Record<PetBuiltinAction, IconComponent> = {
  pet: HeartIcon,
  play: SparkIcon,
  feed: CookieIcon,
  nap: MoonIcon,
  dance: MusicIcon,
  talk: TalkIcon,
  bath: BubbleIcon,
  boop: PawIcon,
  spin: OrbitIcon,
  stretch: StretchIcon,
  sing: SingIcon,
  peek: EyeIcon,
  meditate: LotusIcon
};

const EXTENSION_ICONS: Record<Exclude<PetExtensionIcon, "bolt" | "leaf">, IconComponent> = {
  spark: SparkIcon,
  heart: HeartIcon,
  star: SparkIcon,
  music: MusicIcon,
  chat: TalkIcon,
  moon: MoonIcon,
  cookie: CookieIcon,
  wave: WaveIcon,
  orbit: OrbitIcon,
  pulse: PulseIcon
};

function reactionFace(kind: ReactionKind): PetFace {
  if (kind === "nap" || kind === "meditate" || kind === "stretch") return "sleepy";
  if (kind === "peek") return "wink";
  if (kind === "talk") return "open";
  return "happy";
}

function pick<T>(values: readonly T[]): T {
  return values[Math.floor(Math.random() * values.length)]!;
}

interface DragState {
  pointerId: number;
  startX: number;
  startY: number;
  originX: number;
  originY: number;
  moved: boolean;
}

/** The single companion on the desktop or launcher. */
export function PetOverlay() {
  const { t } = useI18n();
  const { mode } = useShell();
  const { preferences } = useShellPreferences();
  const disabled = useDisabledApps();
  const navigate = useNavigate();
  const owner = preferences?.ownerId ?? null;
  const pet = usePet(owner);
  const extensions = usePetActions();

  const layerRef = useRef<HTMLDivElement>(null);
  const companionRef = useRef<HTMLDivElement>(null);
  const position = useRef(DEFAULT_PET_POSITION);
  const drag = useRef<DragState | null>(null);
  const suppressClick = useRef(false);
  const reactionTimer = useRef<number | null>(null);
  const menuTimer = useRef<number | null>(null);
  const nonce = useRef(0);
  const [dragging, setDragging] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [reaction, setReaction] = useState<{ kind: ReactionKind; nonce: number } | null>(null);
  const [sustained, setSustained] = useState<PetBuiltinAction | null>(null);
  const [speech, setSpeech] = useState<string | null>(null);

  const showMenu = useCallback(() => {
    setMenuOpen(true);
    if (menuTimer.current) window.clearTimeout(menuTimer.current);
    menuTimer.current = window.setTimeout(() => setMenuOpen(false), 9000);
  }, []);

  const reactTo = useCallback((kind: ReactionKind, options: { source?: string; speech?: string } = {}) => {
    if (!pet) return;
    const nextSustained = SUSTAINED_ACTIONS.has(kind);

    if (nextSustained && sustained === kind) {
      if (reactionTimer.current) window.clearTimeout(reactionTimer.current);
      setSustained(null);
      setReaction(null);
      setSpeech(null);
      return;
    }

    if (reactionTimer.current) window.clearTimeout(reactionTimer.current);
    reactionTimer.current = null;
    nonce.current += 1;
    setSustained(nextSustained ? kind as PetBuiltinAction : null);
    setReaction({ kind, nonce: nonce.current });
    const lines = kind === "custom" ? null : REACTION_LINES[kind];
    setSpeech(pet.quiet ? null : options.speech ?? (lines ? t(pick(lines)) : pet.name));
    showMenu();
    if (!nextSustained) {
      reactionTimer.current = window.setTimeout(() => {
        setReaction(null);
        setSpeech(null);
      }, 2200);
    }
    publishPetInteraction({ action: kind, petId: "companion", ...(options.source ? { source: options.source } : {}) });
  }, [pet, showMenu, sustained, t]);

  useEffect(() => subscribePetCommands((command) => reactTo(command.action, command.source ? { source: command.source } : {})), [reactTo]);

  useEffect(() => {
    if (pet) return;
    setSustained(null);
    setReaction(null);
    setSpeech(null);
  }, [pet]);

  useEffect(() => {
    if (!pet) {
      publishPetState(null);
      return;
    }
    publishPetState({
      id: "companion",
      name: pet.name,
      quiet: pet.quiet,
      render: "3d",
      temperament: "balanced",
      mood: sustained === "nap" ? "sleeping" : "curious",
      vitality: 0,
      hunger: 0,
      bond: 0,
      sleeping: sustained === "nap"
    });
    return () => publishPetState(null);
  }, [pet?.name, pet?.quiet, sustained]);

  useEffect(() => {
    const next = getPetPosition(owner);
    position.current = next;
    const companion = companionRef.current;
    if (!companion) return;
    companion.style.setProperty("--pet-x", String(next.x));
    companion.style.setProperty("--pet-y", String(next.y));
  }, [owner, mode]);

  useEffect(() => () => {
    if (reactionTimer.current) window.clearTimeout(reactionTimer.current);
    if (menuTimer.current) window.clearTimeout(menuTimer.current);
  }, []);

  if (!pet || disabled.includes("pets")) return null;
  if (mode !== "desktop" && mode !== "launcher") return null;
  if (pet.placement !== "both" && pet.placement !== mode) return null;

  const applyPosition = (value: { x: number; y: number }) => {
    companionRef.current?.style.setProperty("--pet-x", String(value.x));
    companionRef.current?.style.setProperty("--pet-y", String(value.y));
  };

  const beginDrag = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (event.pointerType === "mouse" && event.button !== 0) return;
    try {
      event.currentTarget.setPointerCapture(event.pointerId);
    } catch {
      // Pointer capture is an optimisation.
    }
    drag.current = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      originX: position.current.x,
      originY: position.current.y,
      moved: false
    };
  };

  const moveDrag = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const active = drag.current;
    if (!active || active.pointerId !== event.pointerId) return;
    const dx = event.clientX - active.startX;
    const dy = event.clientY - active.startY;
    if (!active.moved && Math.abs(dx) + Math.abs(dy) < 5) return;
    active.moved = true;
    setDragging(true);
    const rect = layerRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return;
    const next = clampPetPosition({ x: active.originX + dx / rect.width, y: active.originY + dy / rect.height });
    position.current = next;
    applyPosition(next);
  };

  const endDrag = (event: ReactPointerEvent<HTMLButtonElement>) => {
    const active = drag.current;
    if (!active || active.pointerId !== event.pointerId) return;
    drag.current = null;
    try {
      event.currentTarget.releasePointerCapture(event.pointerId);
    } catch {
      // Already released.
    }
    if (active.moved) {
      savePetPosition(owner, position.current);
      suppressClick.current = true;
      window.setTimeout(() => {
        suppressClick.current = false;
      }, 0);
    }
    setDragging(false);
  };

  const cancelDrag = () => {
    drag.current = null;
    setDragging(false);
  };

  const activate = () => {
    if (suppressClick.current) {
      suppressClick.current = false;
      return;
    }
    if (sustained) {
      setSustained(null);
      setReaction(null);
      setSpeech(null);
      return;
    }
    reactTo("pet");
  };

  const toggleQuiet = () => {
    if (!owner || !pet) return;
    updatePet(owner, { quiet: !pet.quiet });
    setSpeech(null);
    if (!sustained) setReaction(null);
    showMenu();
  };

  const displayPet = reaction ? { ...pet, face: reactionFace(reaction.kind) } : pet;

  return (
    <div ref={layerRef} className={`pet-overlay pet-overlay--${mode}`} data-placement={pet.placement}>
      <div
        ref={companionRef}
        className={`pet-overlay__companion pet-body-color-${pet.bodyColor} pet-accent-color-${pet.accentColor}${menuOpen ? " is-open" : ""}${dragging ? " is-dragging" : ""}${pet.quiet ? " is-quiet" : ""}`}
        data-shape={pet.shape}
        data-finish={pet.finish}
      >
        <button
          type="button"
          className="pet-overlay__button"
          aria-label={t("pets.interact", { name: pet.name })}
          title={pet.name}
          draggable={false}
          onDragStart={(event) => event.preventDefault()}
          onPointerDown={beginDrag}
          onPointerMove={moveDrag}
          onPointerUp={endDrag}
          onPointerCancel={cancelDrag}
          onLostPointerCapture={cancelDrag}
          onClick={activate}
          onFocus={showMenu}
          onMouseEnter={showMenu}
        >
          <PetCanvas pet={displayPet} size={pet.size} motion={reaction} sustained={sustained} />
        </button>

        <PetEffects kind={sustained ?? reaction?.kind ?? null} sustained={Boolean(sustained)} quiet={pet.quiet} />

        <div className="pet-overlay__menu">
          <div className="pet-overlay__status">
            <span className="pet-overlay__name" role="status" aria-live="polite">{speech ?? pet.name}</span>
            {pet.quiet ? <span className="pet-overlay__quiet">{t("pets.quietBadge")}</span> : null}
          </div>
          <div className="pet-overlay__actions" role="toolbar" aria-label={t("pets.actions")}>
            {PET_ACTION_IDS.map((action) => {
              const Icon = ACTION_ICONS[action];
              const active = sustained === action;
              const stopLabel = STOP_LABELS[action];
              const label = active && stopLabel ? t(stopLabel) : t(`pets.action.${action}` as MessageKey);
              return <button
                key={action}
                type="button"
                className={`pet-overlay__action${active ? " is-active" : ""}`}
                aria-label={label}
                title={label}
                aria-pressed={SUSTAINED_ACTIONS.has(action) ? active : undefined}
                onClick={() => reactTo(action)}
              ><Icon /></button>;
            })}
            {extensions.map((action) => {
              const Icon = action.icon && action.icon in EXTENSION_ICONS ? EXTENSION_ICONS[action.icon as keyof typeof EXTENSION_ICONS] : SparkIcon;
              return <button key={action.id} type="button" className="pet-overlay__action" aria-label={action.label} title={action.label} onClick={() => { reactTo("custom", { speech: action.label }); invokePetAction(action.id); }}><Icon /></button>;
            })}
            <button type="button" className="pet-overlay__action" aria-label={pet.quiet ? t("pets.quietOff") : t("pets.quietOn")} title={pet.quiet ? t("pets.quietOff") : t("pets.quietOn")} onClick={toggleQuiet}><QuietIcon quiet={pet.quiet} /></button>
            <button type="button" className="pet-overlay__action" aria-label={t("pets.action.edit")} title={t("pets.action.edit")} onClick={openStudio}><EditIcon /></button>
          </div>
        </div>
      </div>
    </div>
  );

  function openStudio() {
    showMenu();
    navigate("/app/pets");
  }
}
