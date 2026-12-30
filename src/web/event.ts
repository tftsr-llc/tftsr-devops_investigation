/** Web edition stand-in for `@tauri-apps/api/event`: one WebSocket for all events. */

import { token } from "./core";

export interface Event<T> {
  event: string;
  id: number;
  payload: T;
}
export type EventCallback<T> = (event: Event<T>) => void;
export type UnlistenFn = () => void;

const handlers = new Map<string, Set<EventCallback<unknown>>>();
let socket: WebSocket | null = null;
let nextId = 0;

function send(message: object): void {
  if (socket && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(message));
}

function connect(): void {
  if (socket) return;
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const current = token();
  socket = new WebSocket(
    `${scheme}://${location.host}/api/events`,
    current ? ["trcaa", current] : ["trcaa"]
  );
  socket.onopen = () => handlers.forEach((_, name) => send({ listen: name }));
  socket.onmessage = (message) => {
    const { event, payload } = JSON.parse(String(message.data)) as Event<unknown>;
    handlers.get(event)?.forEach((handler) => handler({ event, id: nextId++, payload }));
  };
  socket.onclose = () => {
    socket = null;
    if (handlers.size > 0) setTimeout(connect, 2000);
  };
}

export function resetEvents(): void {
  handlers.clear();
  socket = null;
}

export async function listen<T>(name: string, handler: EventCallback<T>): Promise<UnlistenFn> {
  const callback = handler as EventCallback<unknown>;
  const existing = handlers.get(name);
  if (existing) {
    existing.add(callback);
  } else {
    handlers.set(name, new Set([callback]));
    connect();
    // Sent now if the socket is open, otherwise when it opens.
    send({ listen: name });
  }
  return () => {
    const set = handlers.get(name);
    set?.delete(callback);
    if (set && set.size === 0) {
      handlers.delete(name);
      send({ unlisten: name });
    }
  };
}
