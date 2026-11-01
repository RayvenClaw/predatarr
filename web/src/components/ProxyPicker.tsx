import { useQuery } from "@tanstack/react-query";
import { useId } from "react";
import { Link } from "react-router";
import { api, unwrap, type Schemas } from "../api/client";
import { Chip, ui } from "./ui";
import s from "./ProxyPicker.module.css";

export type Proxy = Schemas["ProxyOut"];

export const PROXIES = ["proxies"] as const;

export function useProxies() {
  return useQuery({
    queryKey: PROXIES,
    queryFn: ({ signal }) => unwrap(api.GET("/api/v1/proxies", { signal })),
  });
}

export const SCHEME_LABEL: Record<Proxy["scheme"], string> = {
  socks5h: "SOCKS5, names resolved at the proxy",
  socks5: "SOCKS5, names resolved here",
  https: "HTTPS",
  http: "HTTP",
  wireguard: "WireGuard VPN",
  openvpn: "OpenVPN",
};

/** A proxy's address as a list shows it. A VPN's is a server, so it says what it is instead. */
export const addressOf = (p: Proxy) =>
  `${p.scheme}://${p.host.includes(":") ? `[${p.host}]` : p.host}:${p.port}`;

/** A saved proxy, or none, as a list to pick from: what each one is stays on screen. */
export function ProxyPicker({
  legend,
  hint,
  value,
  onChange,
  disabled = false,
}: {
  legend: string;
  hint: string;
  value: number | null;
  onChange: (proxy: number | null) => void;
  disabled?: boolean;
}) {
  const name = useId();
  const proxies = useProxies();
  const saved = proxies.data ?? [];
  // A chosen proxy this list cannot show still has to read as chosen.
  const unknown = value !== null && proxies.data && !saved.some((p) => p.id === value);
  return (
    <fieldset className={s.picker} disabled={disabled}>
      <legend className={s.legend}>{legend}</legend>
      <p className={ui.hint}>{hint}</p>
      <div className={s.options}>
        <label className={s.option}>
          <input
            type="radio"
            name={name}
            checked={value === null}
            onChange={() => onChange(null)}
          />
          <span>Direct</span>
        </label>
        {saved.map((p) => (
          <label key={p.id} className={s.option}>
            <input
              type="radio"
              name={name}
              checked={value === p.id}
              onChange={() => onChange(p.id)}
            />
            <span className={s.name}>{p.name}</span>
            <code className={s.host}>{addressOf(p)}</code>
            {p.last_test_ok === false && <Chip tone="danger">Test failed</Chip>}
          </label>
        ))}
        {unknown && (
          <label className={s.option}>
            <input type="radio" name={name} checked readOnly />
            <span>Saved proxy {value}</span>
          </label>
        )}
      </div>
      {proxies.data?.length === 0 && (
        <p className={ui.hint}>
          No proxies yet.{" "}
          <Link to="/settings/connections#settings-proxies">Add one in Settings</Link>.
        </p>
      )}
    </fieldset>
  );
}
