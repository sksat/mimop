import { useMomentaryButton } from "./useMomentaryButton";

export function MomentaryButton({ name, enabled, onButton }: {
  name: string;
  enabled: boolean;
  onButton: (name: string, pressed: boolean) => void;
}) {
  const handlers = useMomentaryButton(name, enabled, onButton);
  return <button type="button" disabled={!enabled} {...handlers}>{name}</button>;
}
