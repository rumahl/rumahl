# Kinetic shell motion

The shell combines one CSS kinetics layer with Motion springs for interactive
surfaces. Everything decorative is subordinate to the existing motion policy:
`data-animations="off"`, performance mode and `prefers-reduced-motion` still
disable it.

## CSS layer

`shell/kinetics.css` is imported after the component styles but before
`motion.css`. It defines shared spring easings and adds:

- spring-in for launcher/desktop surfaces
- a short staggered pop for app tiles and desktop shortcuts
- planted hover/press transforms on tiles, dock icons, menus and settings rows
- a spring menu/popover entrance
- floating desktop-widget entrances and hover lift
- dock entry plus a launch bounce
- toast sheen, status-dot pop and a countdown progress channel

`motion.css` remains last and owns the global off switch.

## Toasts

Toasts use Motion with a real spring (`stiffness`/`damping`/`mass`), not a fixed
duration tween. Each notification begins as the 44px Ding pill with its status
glyph and stays there for the 450ms arrival beat. Then the **same card grows in
width and height** to its measured content size, revealing copy and actions a
beat later with a small blur/translate. Closing reverses the sequence: copy
erases, the card shrinks back to the dot with a firm spring, and only then fades
and leaves the stack. Up to
three cards stack (newest nearest the corner); older cards animate their measured
height as new cards open, and further calls collapse into a `+n` badge. Repeated
identical messages bump an `×n` counter. The card can be dragged horizontally to
dismiss. Hover and keyboard focus pause the auto-dismiss timer; a thin progress
line shows the remaining duration. Updated content rolls in again without
replacing the surface.

The visual surface mirrors Ding: opaque light/dark card, 22px radius, status
glyph on the left, compact title/meta/count line, optional description, inline
action pills and a close button only when the toast is persistent or actionable.

The API mirrors Ding's common surface: `toast.success/error/warning/info/loading`,
`toast.promise`, `toast.update`, `toast.dismiss`, `toast.configure({ position,
maxVisible })`, plus `window.__rumahlDebug.toast(message)` for development.

## Interaction rules

- Entrances overshoot slightly, then return to rest.
- Press feedback is faster and tighter than hover feedback.
- Windows, launcher pages and menus use the same spring family.
- Toasts and small controls never animate layout beyond their own surface.
- Activity indicators (spinners/progress) survive the motion switch because a
  stopped spinner would falsely look frozen.
