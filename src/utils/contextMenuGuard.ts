const TEXT_ENTRY_SELECTOR = [
  "input:not([type])",
  'input[type="text"]',
  'input[type="search"]',
  'input[type="number"]',
  'input[type="email"]',
  'input[type="url"]',
  'input[type="tel"]',
  'input[type="password"]',
  'input[type="date"]',
  'input[type="datetime-local"]',
  'input[type="time"]',
  "textarea",
  '[contenteditable]:not([contenteditable="false"])',
].join(",");

const NATIVE_MENU_SELECTOR = `${TEXT_ENTRY_SELECTOR},a[href],[data-native-context-menu]`;

function hasTextSelection(): boolean {
  const selection = window.getSelection();
  return Boolean(
    selection && !selection.isCollapsed && selection.toString().trim(),
  );
}

function shouldKeepNativeMenu(event: MouseEvent): boolean {
  const target = event.target;
  if (target instanceof Element && target.closest(NATIVE_MENU_SELECTOR)) {
    return true;
  }
  return hasTextSelection();
}

/**
 * Suppresses the WebView default context menu outside areas where it is useful.
 *
 * Existing component menus call preventDefault before the event bubbles here, so
 * they are left untouched. Text entry, links, explicit opt-ins and selected text
 * keep the native menu for copy/paste and link actions.
 */
export function installContextMenuGuard(): () => void {
  const onContextMenu = (event: MouseEvent) => {
    if (event.defaultPrevented) return;
    if (shouldKeepNativeMenu(event)) return;
    event.preventDefault();
  };

  document.addEventListener("contextmenu", onContextMenu);
  return () => document.removeEventListener("contextmenu", onContextMenu);
}
