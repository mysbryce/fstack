import { useEffect, useReducer, useState } from "react";
import type { StreamEvent, WorkspaceState } from "@shared/types";

function reduce(state: WorkspaceState | null, e: StreamEvent): WorkspaceState | null {
  if (e.type === "snapshot") return e.state;
  if (!state) return state;
  switch (e.type) {
    case "log":
      return state.log.at(-1)?.id === e.entry.id ? state : { ...state, log: [...state.log, e.entry] };
    case "session": {
      const others = state.sessions.filter((s) => s.name !== e.session.name);
      const i = state.sessions.findIndex((s) => s.name === e.session.name);
      const sessions = i === -1 ? [...others, e.session] : state.sessions.map((s, j) => (j === i ? e.session : s));
      return { ...state, sessions };
    }
    case "removed":
      return { ...state, sessions: state.sessions.filter((s) => s.name !== e.name), retired: e.retired };
    case "draft": {
      const drafts = { ...state.drafts };
      if (e.text) drafts[e.name] = e.text;
      else delete drafts[e.name];
      return { ...state, drafts };
    }
    case "paused":
      return { ...state, paused: e.paused };
    case "workspace":
      return { ...state, workspace: e.workspace };
    case "shared":
      return { ...state, shared: e.shared };
    case "board":
      return { ...state, board: e.board };
    case "review":
      return { ...state, review: e.review };
    case "turn":
      return { ...state, turns: [...state.turns, e.stat].slice(-500) };
    case "thinking": {
      const thinking = { ...state.thinking };
      if (e.text) thinking[e.name] = e.text;
      else delete thinking[e.name];
      return { ...state, thinking };
    }
    case "health": {
      const health = { ...state.health };
      if (e.health) health[e.name] = e.health;
      else delete health[e.name];
      return { ...state, health };
    }
  }
}

/**
 * Live workspace state over SSE. EventSource reconnects by itself and each reconnect starts with a fresh snapshot.
 * Mount the caller with key={id} so switching workspaces starts from empty state.
 */
export function useWorkspaceStream(id: string) {
  const [state, dispatch] = useReducer(reduce, null);
  const [connected, setConnected] = useState(true);
  useEffect(() => {
    const source = new EventSource(`/api/workspaces/${id}/stream`);
    source.onmessage = (msg) => dispatch(JSON.parse(msg.data));
    source.onopen = () => setConnected(true);
    source.onerror = () => setConnected(false);
    return () => source.close();
  }, [id]);
  return { state, connected };
}
