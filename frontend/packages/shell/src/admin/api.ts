import type { ShellUserRole } from "@rumahl/contracts";

export type AdminUserStatus = "active" | "locked" | "disabled";

export interface AdminUser {
  id: string;
  username: string;
  displayName: string;
  status: AdminUserStatus;
  role: ShellUserRole;
}

export interface AdminSession {
  sessionId: string;
  userId: string;
  username: string;
  displayName: string;
  authenticatedAt: number;
  lastSeenAt: number;
  expiresAt: number;
  revokedAt: number | null;
  active: boolean;
  /** Present for the account's own session list. */
  current?: boolean;
  /** Browser user agent observed for this session. */
  userAgent?: string | null;
  /** Most recent client IP address observed for this session. */
  ipAddress?: string | null;
  /** Most recent client MAC address resolved from the local network. */
  macAddress?: string | null;
}

export interface AdminAuditEntry {
  sequence: number;
  at: number;
  actor: string;
  action: string;
  outcome: "success" | "denied" | "failure";
  target: string | null;
}

export class AdminRequestError extends Error {
  constructor(readonly status: number) {
    super(`administration request failed with ${status}`);
    this.name = "AdminRequestError";
  }
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(path, {
    ...init,
    credentials: "same-origin",
    cache: "no-store",
    headers: { Accept: "application/json", ...init?.headers }
  });
  if (!response.ok) throw new AdminRequestError(response.status);
  if (response.status === 204) return undefined as T;
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

function mutation(method: string, body?: unknown): RequestInit {
  return {
    method,
    headers: { "Content-Type": "application/json" },
    ...(body === undefined ? {} : { body: JSON.stringify(body) })
  };
}

export async function listAdminUsers(): Promise<AdminUser[]> {
  return (await request<{ users: AdminUser[] }>("/api/v1/admin/users")).users;
}

export async function createAdminUser(input: {
  username: string;
  displayName: string;
  password: string;
  role: ShellUserRole;
}): Promise<AdminUser> {
  return request<AdminUser>("/api/v1/admin/users", mutation("POST", input));
}

export async function updateAdminUser(
  id: string,
  input: { status?: AdminUserStatus; role?: ShellUserRole; username?: string; displayName?: string }
): Promise<AdminUser> {
  return request<AdminUser>(`/api/v1/admin/users/${encodeURIComponent(id)}`, mutation("PATCH", input));
}

export async function deleteAdminUser(id: string): Promise<void> {
  await request(`/api/v1/admin/users/${encodeURIComponent(id)}`, mutation("DELETE"));
}

export async function resetAdminPassword(id: string, password: string): Promise<void> {
  await request(`/api/v1/admin/users/${encodeURIComponent(id)}/password`, mutation("POST", { password }));
}

export async function listAdminSessions(): Promise<AdminSession[]> {
  return (await request<{ sessions: AdminSession[] }>("/api/v1/admin/sessions")).sessions;
}

export async function revokeAdminSession(sessionId: string): Promise<void> {
  await request(`/api/v1/admin/sessions/${encodeURIComponent(sessionId)}`, mutation("DELETE"));
}

export async function listUserSessions(): Promise<AdminSession[]> {
  return (await request<{ sessions: AdminSession[] }>("/api/v1/shell/sessions")).sessions;
}

export async function revokeUserSession(sessionId: string): Promise<void> {
  await request(`/api/v1/shell/sessions/${encodeURIComponent(sessionId)}`, mutation("DELETE"));
}

export async function listAdminAudit(limit = 50, offset = 0): Promise<AdminAuditEntry[]> {
  const query = new URLSearchParams({ limit: String(limit), offset: String(offset) });
  return (await request<{ events: AdminAuditEntry[] }>(`/api/v1/admin/audit?${query}`)).events;
}

export type AdminPolicyKind = "boolean" | "number" | "text" | "list";
export type AdminPolicyValue = boolean | number | string | readonly string[];

export interface AdminPolicyDefinition {
  key: string;
  /** Policy area (`rumahl.<area>.<name>`), used to group the editor. */
  area: string;
  kind: AdminPolicyKind;
  default: AdminPolicyValue;
  minimum: number | null;
  maximum: number | null;
  description: string;
}

export interface AdminPolicyAssignment {
  subject: string;
  key: string;
  value: AdminPolicyValue;
}

export interface AdminPolicies {
  policiesVersion: 1;
  policies: AdminPolicyDefinition[];
  assignments: AdminPolicyAssignment[];
}

export interface AdminGroup {
  id: string;
  name: string;
  members: string[];
}

export async function listAdminPolicies(): Promise<AdminPolicies> {
  return request<AdminPolicies>("/api/v1/admin/policies");
}

export async function setAdminPolicy(
  subject: string,
  key: string,
  value: AdminPolicyValue | null
): Promise<void> {
  await request("/api/v1/admin/policies", mutation("PUT", { subject, key, value }));
}

export async function listAdminGroups(): Promise<AdminGroup[]> {
  return (await request<{ groups: AdminGroup[] }>("/api/v1/admin/groups")).groups;
}

export async function createAdminGroup(name: string): Promise<AdminGroup> {
  return request<AdminGroup>("/api/v1/admin/groups", mutation("POST", { name }));
}

export async function deleteAdminGroup(id: string): Promise<void> {
  await request(`/api/v1/admin/groups/${encodeURIComponent(id)}`, mutation("DELETE"));
}

export async function updateAdminGroupMembers(
  id: string,
  add: readonly string[],
  remove: readonly string[]
): Promise<AdminGroup> {
  return request<AdminGroup>(
    `/api/v1/admin/groups/${encodeURIComponent(id)}/members`,
    mutation("PUT", { add, remove })
  );
}
