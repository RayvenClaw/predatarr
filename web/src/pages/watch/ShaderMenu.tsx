/**
 * The picture shader control (docs/specs/streaming.md §41): a button in the skin's control bar, next
 * to its settings button, and a menu of the shipped presets in sections, drawn like the skin's own
 * menus (BarControls).
 */
import { useEffect, useId, useState } from "react";
import { BarButton, BarCheck, BarHead, BarIcon, useBarMenu } from "./BarControls";
import { GROUPS, OFF, PRESETS, type Choice } from "./shaders/catalogue";
import s from "./Watch.module.css";

/** How long the name of a newly picked shader shows over the film. */
const FLASH_MS = 1500;

export function ShaderMenu({
  shader,
  onShader,
  onOpenChange,
}: {
  shader: Choice;
  onShader: (choice: Choice) => void;
  onOpenChange: (open: boolean) => void;
}) {
  const [flash, setFlash] = useState<string | null>(null);
  const id = useId();
  const { open, toggle, anchor, trigger, menuProps } = useBarMenu(onOpenChange);
  const current = PRESETS.find((p) => p.id === shader);

  useEffect(() => {
    if (!flash) return;
    const t = setTimeout(() => setFlash(null), FLASH_MS);
    return () => clearTimeout(t);
  }, [flash]);

  const choose = (next: Choice) => {
    toggle(false);
    trigger.current?.focus({ preventScroll: true });
    if (next === shader) return;
    onShader(next);
    setFlash(next === OFF ? "Shader off" : (PRESETS.find((p) => p.id === next)?.name ?? null));
  };

  const item = (choice: Choice, name: string, hint?: string) => (
    <button
      key={choice}
      type="button"
      role="menuitemradio"
      aria-checked={choice === shader}
      // The hint is read after the name, not as part of it.
      aria-label={hint ? name : undefined}
      aria-description={hint}
      className={s.barItem}
      onClick={() => choose(choice)}
    >
      <span className={s.barItemName}>{name}</span>
      {hint && (
        <span className={s.barItemHint} aria-hidden="true">
          {hint}
        </span>
      )}
      <BarCheck />
    </button>
  );

  return (
    <>
      <div ref={anchor} hidden />
      <BarButton
        slot="shader"
        trigger={trigger}
        label="Picture shader"
        description={current ? current.name : "Off"}
        tip={current ? `Picture shader: ${current.name}` : "Picture shader: off"}
        open={open}
        controls={id}
        on={current !== undefined}
        onClick={() => toggle(!open)}
      >
        {/* Two four-pointed stars, outlined while off and filled while a shader runs. */}
        <BarIcon on={current !== undefined}>
          <path d="M10 3.5l1.8 5.7 5.7 1.8-5.7 1.8L10 18.5l-1.8-5.7L2.5 11l5.7-1.8z" />
          <path d="M18.5 2.5l.8 2.2 2.2.8-2.2.8-.8 2.2-.8-2.2-2.2-.8 2.2-.8z" />
          <path d="M18 15l.6 1.9 1.9.6-1.9.6L18 20l-.6-1.9-1.9-.6 1.9-.6z" />
        </BarIcon>
      </BarButton>
      {open && (
        <div {...menuProps} id={id} role="menu" aria-label="Picture shader">
          <BarHead title="Picture shader" note="Runs on this device" />
          {item(OFF, "Off")}
          {GROUPS.map((g) => (
            <div key={g.id} role="group" aria-label={g.name} className={s.barGroup}>
              <div className={s.barGroupName} aria-hidden="true">
                {g.name}
              </div>
              {PRESETS.filter((p) => p.group === g.id).map((p) => item(p.id, p.name, p.hint))}
            </div>
          ))}
        </div>
      )}
      {flash && (
        <p role="status" className={s.shaderFlash}>
          {flash}
        </p>
      )}
    </>
  );
}
