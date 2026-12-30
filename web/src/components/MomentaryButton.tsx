import { useMomentaryButton } from "@sksat/mimop-component-view";

export function MomentaryButton({ name, enabled, disabledReason, onButton }: {
  name: string;
  enabled: boolean;
  disabledReason?: string;
  onButton: (name: string, pressed: boolean) => void;
}) {
  const handlers = useMomentaryButton(name, enabled, onButton);
  return <button type="button" disabled={!enabled} aria-description={disabledReason} {...handlers}>{name}</button>;
}
