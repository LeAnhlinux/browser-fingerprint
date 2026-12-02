import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import type {
  BulkCreateInput,
  CoreInfo,
  LocaleApplyResult,
  ProxyImportResult,
  ProxyProtocol,
  Group,
  NewProxy,
  Profile,
  ProfileFilter,
  ProfileInput,
  ProfileUpdate,
  CookieImportResult,
  Extension,
  ProfileView,
  ProxyPatch,
  ProxyView,
  RunInfo,
  FingerprintSnapshot,
  CapMonsterStatus
} from './types'

const call = <T>(method: string, ...args: unknown[]): Promise<T> =>
  invoke<T>('bf_call', { method, args })

/** Đăng ký sự kiện, trả hàm huỷ đăng ký đồng bộ như bản Electron. */
function on<T>(event: string, cb: (payload: T) => void): () => void {
  let un: UnlistenFn | null = null
  let cancelled = false
  void listen<T>(event, (e) => cb(e.payload)).then((f) => {
    if (cancelled) f()
    else un = f
  }).catch(() => {})
  return () => {
    cancelled = true
    un?.()
  }
}

export const bridge = {
  onChange: (cb: () => void) => on<null>('bf-change', () => cb()),
  onEngineProgress: (cb: (received: number, total: number) => void) =>
    on<[number, number]>('bf-engine-progress', ([r, t]) => cb(r, t))
}

export interface ApiStatus {
  enabled: boolean
  running: boolean
  port: number
  error: string | null
}

export const api = {
  info: () => call<CoreInfo>('info'),
  installEngine: () => invoke<void>('install_engine'),
  listProfiles: (filter: ProfileFilter = {}) => call<ProfileView[]>('listProfiles', filter),
  createProfile: (input: ProfileInput) => call<Profile>('createProfile', input),
  updateProfile: (id: string, patch: ProfileUpdate) => call<Profile>('updateProfile', id, patch),
  importCookies: (id: string, text: string) => call<CookieImportResult>('importCookies', id, text),
  exportCookies: (id: string) =>
    invoke<{ saved: boolean; count: number }>('export_cookies', { profileId: id }),
  listExtensions: () => call<Extension[]>('listExtensions'),
  addExtension: (kind: 'folder' | 'file') =>
    invoke<Extension | null>('add_extension', { kind }),
  deleteExtension: (id: string) => call<void>('deleteExtension', id),
  updateExtension: (id: string, kind: 'folder' | 'file') =>
    invoke<{ before: Extension; after: Extension } | null>('update_extension', { id, kind }),
  setProfileExtensions: (id: string, extensionIds: string[]) =>
    call<void>('setProfileExtensions', id, extensionIds),
  setGroupExtensions: (groupId: string, extensionIds: string[]) =>
    call<void>('setGroupExtensions', groupId, extensionIds),
  listGroupExtensions: () => call<Record<string, string[]>>('listGroupExtensions'),
  deleteProfile: (id: string) => call<void>('deleteProfile', id),
  measureFingerprint: (id: string) => call<FingerprintSnapshot>('measureFingerprint', id),
  regenerateFingerprint: (id: string) => call<Profile>('regenerateFingerprint', id),
  listGroups: () => call<Group[]>('listGroups'),
  createGroup: (name: string) => call<Group>('createGroup', name),
  renameGroup: (id: string, name: string) => call<void>('renameGroup', id, name),
  deleteGroup: (id: string) => call<void>('deleteGroup', id),
  listProxies: () => call<ProxyView[]>('listProxies'),
  createProxy: (input: NewProxy) => call<ProxyView>('createProxy', input),
  updateProxy: (id: string, patch: ProxyPatch) => call<ProxyView>('updateProxy', id, patch),
  deleteProxy: (id: string) => call<void>('deleteProxy', id),
  importProxies: (text: string, defaultProtocol: ProxyProtocol) =>
    call<ProxyImportResult>('importProxies', text, defaultProtocol),
  checkProxy: (id: string) => call<ProxyView>('checkProxy', id),
  checkProxies: (ids: string[]) => call<void>('checkProxies', ids),
  createProfilesBulk: (input: BulkCreateInput) => call<Profile[]>('createProfilesBulk', input),
  updateProfilesBulk: (
    ids: string[],
    patch: { groupId?: string | null; proxyId?: string | null }
  ) => call<number>('updateProfilesBulk', ids, patch),
  assignUnusedProxies: (ids: string[]) => call<number>('assignUnusedProxies', ids),
  applyProxyLocale: (ids: string[]) => call<LocaleApplyResult>('applyProxyLocale', ids),
  apiStatus: () => invoke<ApiStatus>('api_status'),
  revealApiToken: () => invoke<boolean>('reveal_api_token'),
  capmonsterStatus: () => call<CapMonsterStatus>('capmonsterStatus'),
  setCapMonsterKey: (key: string | null) => call<void>('setCapMonsterKey', key),
  capmonsterBalance: () => call<number>('capmonsterBalance'),
  installCapMonsterExtension: () => call<Extension>('installCapMonsterExtension'),
  launch: (id: string) => call<RunInfo>('launch', id),
  stop: (id: string) => call<void>('stop', id)
}

export function cleanError(e: unknown): string {
  const msg = typeof e === 'string' ? e : e instanceof Error ? e.message : String(e)
  return msg.replace(/^\w*Error: /, '')
}
