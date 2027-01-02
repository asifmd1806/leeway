// The window's state: the open session and its transcript, the lists in the sidebar and on the pages, and which
// panels and dialogs are open. Backend events come in through `onEvent` (fed by the transport in `start`) and change it
// here; the components only read it and call the actions below.
//
// The store is split by area in this folder; this file gathers what the rest of the window imports from it.

export { useApp } from "./state";
export type {
  TextItem,
  ReasoningItem,
  ToolItem,
  ReportItem,
  Item,
  BotView,
  Page,
  RightPanel,
  SettingsPane,
  AppState,
} from "./state";
export { call, ask, answerConfirm } from "./helpers";
export { refreshSessionModels } from "./sessionModels";
export { addMessage, historyItems, onSessionActivity } from "./transcript";
export { onEvent, answerApproval, onArtifacts } from "./events";
export {
  showOpened,
  onSessionOpened,
  pickModel,
  newSession,
  resume,
  newChatIn,
  newChatInSpace,
  openSpacePrimary,
  newChatInFolder,
  send,
  takeDraft,
  isCommand,
  mainQueueKey,
  sendText,
  runCommand,
  interrupt,
  setPermission,
  takeSuggestion,
  setDraft,
  fillInput,
  addToInput,
  rename,
  togglePin,
  toggleArchive,
  deleteOpenSession,
} from "./chat";
export {
  currentDetail,
  defaultDetail,
  useDefaultDetail,
  useDetail,
  chooseSessionView,
  chooseDetail,
  cycleDetail,
} from "./view";
export {
  MCP_RETRIES,
  refreshInfo,
  chooseKeyStore,
  settingsPerm,
  saveSettings,
  refreshSpend,
  setTheme,
  cycleTheme,
  openSettings,
} from "./settings";
export {
  archiveRow,
  chatStatus,
  useChatStatus,
  markSeen,
  refreshSessions,
  setWorkdirInput,
  pickWorkdir,
  setSessionFilter,
  renameRow,
  pinRow,
  deleteRow,
  archiveChats,
  deleteChats,
} from "./sessions";
export type { ChatStatus } from "./sessions";
export {
  projectName,
  byId,
  refreshProjects,
  updateProject,
  updateWorkspace,
  setProjectArchived,
  archiveProjectChats,
  plainProjects,
  removeProject,
  toggleCollapsed,
  createSection,
  renameSection,
  moveSection,
  removeSection,
  setProjectSection,
} from "./projects";
export { spaceById, updateSpace, archiveSpaceChats, removeSpace } from "./spaces";
export { openBot, setPrimaryBot, removeBot } from "./bots";
export {
  showPage,
  railPage,
  railConversations,
  refreshActivity,
  setRightPanel,
  toggleActivity,
  closeActivity,
  setPanelMaximized,
  togglePanelMaximized,
  toggleWorkbench,
  toggleSidebar,
} from "./layout";
export {
  loadBookmarks,
  bookmarkId,
  toggleBookmark,
  removeBookmark,
  forkAt,
  editInFork,
  editInPlace,
  forkCopy,
  openBookmark,
} from "./replies";
export { start } from "./start";
