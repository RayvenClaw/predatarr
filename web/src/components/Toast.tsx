import { X } from "lucide-react";
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { Alert, Button } from "./ui";
import s from "./Toast.module.css";

type ToastTone = "ok" | "info" | "warn" | "danger";

interface ToastItem {
  id: number;
  tone: ToastTone;
  message: ReactNode;
}

/** How long a message stays; an error stays until it is dismissed, so it cannot be missed. */
export const TOAST_MS = 6000;

const ToastContext = createContext<((message: ReactNode, tone?: ToastTone) => void) | null>(null);

/** Shows a short message after something done in the background, such as a finished save. */
export function useToast() {
  const show = useContext(ToastContext);
  if (!show) throw new Error("useToast needs a ToastProvider above it");
  return show;
}

function ToastRow({ item, onDismiss }: { item: ToastItem; onDismiss: (id: number) => void }) {
  useEffect(() => {
    if (item.tone === "danger") return;
    const t = setTimeout(() => onDismiss(item.id), TOAST_MS);
    return () => clearTimeout(t);
  }, [item, onDismiss]);
  const icon = { ok: "✓", info: "i", warn: "⚠", danger: "✕" }[item.tone];
  return (
    <li className={s.item}>
      <Alert tone={item.tone} icon={icon} role={item.tone === "danger" ? "alert" : "status"}>
        {item.message}
      </Alert>
      <Button
        variant="ghost"
        size="sm"
        icon
        aria-label="Dismiss"
        className={s.dismiss}
        onClick={() => onDismiss(item.id)}
      >
        <X size={14} aria-hidden="true" />
      </Button>
    </li>
  );
}

/** Holds the messages and draws them in a corner; put it once, above the pages that use them. */
export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const lastId = useRef(0);
  const dismiss = useCallback((id: number) => setItems((l) => l.filter((t) => t.id !== id)), []);
  // At most four at a time: a burst replaces the oldest, it never covers the page.
  const show = useCallback((message: ReactNode, tone: ToastTone = "ok") => {
    const id = ++lastId.current;
    setItems((l) => [...l.slice(-3), { id, tone, message }]);
  }, []);
  return (
    <ToastContext value={show}>
      {children}
      <ul className={s.region} aria-label="Notifications">
        {items.map((item) => (
          <ToastRow key={item.id} item={item} onDismiss={dismiss} />
        ))}
      </ul>
    </ToastContext>
  );
}
