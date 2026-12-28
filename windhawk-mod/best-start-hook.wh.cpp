// ==WindhawkMod==
// @id              best-start-hook
// @name            Best Start: перехват «Пуска»
// @description     Клавиша Win, кнопка «Пуск» мышью, пальцем и пером открывают меню Best Start вместо обычного «Пуска»
// @version         2026.12.28
// @author          Ovolsan
// @github          https://github.com/Ovolsan
// @include         explorer.exe
// @architecture    x86-64
// @compilerOptions -luser32
// @license         GPL-3.0
// ==/WindhawkMod==

// ==WindhawkModReadme==
/*
# Best Start: перехват «Пуска»

Мод для программы Best Start — лёгкого меню «Пуск» со свободной раскладкой.

Проводник показывает «Пуск» одной функцией (`XamlLauncher::ShowStartView`
в `twinui.pcshell.dll`), как бы его ни открыли: клавишей Win, Ctrl+Esc,
щелчком мыши, касанием пальца или пера по кнопке «Пуск». Мод перехватывает
эту функцию и просит Best Start открыть своё меню. Поэтому перо работает так
же, как мышь, и обычный «Пуск» не мелькает.

- Если Best Start не запущен, открывается обычный «Пуск».
- С зажатым Shift (по желанию) — тоже обычный «Пуск».
- Пункт «Открыть «Пуск» Windows» в Best Start один раз пропускает обычный «Пуск».

Сам мод ничего не рисует и почти ничего не делает: всё меню — в Best Start,
отдельной программе. Ошибка в меню не уронит панель задач.

Символы `twinui.pcshell.dll` Windhawk скачивает при первой загрузке мода.
*/
// ==/WindhawkModReadme==

// ==WindhawkModSettings==
/*
- winKey: true
  $name: Клавиша Win и Ctrl+Esc открывают Best Start
- startButton: true
  $name: Кнопка «Пуск» (мышь, палец, перо) открывает Best Start
- shiftForWindowsStart: true
  $name: С зажатым Shift — обычный «Пуск»
*/
// ==/WindhawkModSettings==

#include <windows.h>
#include <windhawk_utils.h>

#include <atomic>

namespace {

// Имена, общие с Best Start.
constexpr WCHAR kAppWindowClass[] = L"BestStart.Main";
constexpr WCHAR kToggleMessage[] = L"BestStart.Toggle";
constexpr WCHAR kModMutex[] = L"Local\\BestStart.WindhawkHook";
constexpr WCHAR kAllowEvent[] = L"Local\\BestStart.AllowWindowsStart";

// Откуда команда (wParam сообщения): 1 — клавиатура, 2 — кнопка.
constexpr WPARAM kFromKey = 1;
constexpr WPARAM kFromButton = 2;

// Клавиша Win и Ctrl+Esc приходят как способ 1 с флагом 8 (наблюдение на Windows 11).
constexpr int kShowMethodKeyboard = 1;
constexpr int kShowFlagKeyboard = 0x8;

std::atomic<bool> g_winKey{true};
std::atomic<bool> g_startButton{true};
std::atomic<bool> g_shift{true};
HANDLE g_mutex = nullptr;
UINT g_toggleMessage = 0;

void LoadSettings() {
    g_winKey = Wh_GetIntSetting(L"winKey") != 0;
    g_startButton = Wh_GetIntSetting(L"startButton") != 0;
    g_shift = Wh_GetIntSetting(L"shiftForWindowsStart") != 0;
}

// Best Start попросил один раз пропустить обычный «Пуск».
bool WindowsStartRequested() {
    HANDLE ev = OpenEventW(SYNCHRONIZE | EVENT_MODIFY_STATE, FALSE, kAllowEvent);
    if (!ev) {
        return false;
    }
    bool set = WaitForSingleObject(ev, 0) == WAIT_OBJECT_0;
    CloseHandle(ev);
    return set;
}

using XamlLauncher_ShowStartView_t = HRESULT(WINAPI*)(void* pThis, int showMethod, int showFlags);
XamlLauncher_ShowStartView_t XamlLauncher_ShowStartView_Original;

HRESULT WINAPI XamlLauncher_ShowStartView_Hook(void* pThis, int showMethod, int showFlags) {
    bool keyboard = showMethod == kShowMethodKeyboard && (showFlags & kShowFlagKeyboard);
    bool enabled = keyboard ? g_winKey.load() : g_startButton.load();
    HWND app = FindWindowW(kAppWindowClass, nullptr);
    bool shift = g_shift && (GetAsyncKeyState(VK_SHIFT) & 0x8000);
    if (!enabled || !app || shift || WindowsStartRequested()) {
        return XamlLauncher_ShowStartView_Original(pThis, showMethod, showFlags);
    }
    // Проводник сейчас обрабатывает ввод пользователя и может отдать фокус меню.
    DWORD pid = 0;
    GetWindowThreadProcessId(app, &pid);
    if (pid) {
        AllowSetForegroundWindow(pid);
    }
    // Не дошло (Best Start завис или закрывается) — пусть откроется обычный «Пуск».
    if (!PostMessageW(app, g_toggleMessage, keyboard ? kFromKey : kFromButton, 0)) {
        return XamlLauncher_ShowStartView_Original(pThis, showMethod, showFlags);
    }
    return S_OK;
}

// В отдельном процессе папок Проводника «Пуска» нет.
bool IsFolderWindowsProcess() {
    WCHAR* cmd = GetCommandLineW();
    return wcsstr(cmd, L"/factory") || wcsstr(cmd, L"-Embedding") || wcsstr(cmd, L"-embedding") || wcsstr(cmd, L"/separate");
}

}  // namespace

BOOL Wh_ModInit() {
    Wh_Log(L">");
    if (IsFolderWindowsProcess()) {
        return FALSE;
    }
    LoadSettings();
    g_toggleMessage = RegisterWindowMessageW(kToggleMessage);

    HMODULE module = LoadLibraryExW(L"twinui.pcshell.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!module) {
        Wh_Log(L"Не загрузился twinui.pcshell.dll");
        return FALSE;
    }
    WindhawkUtils::SYMBOL_HOOK hooks[] = {
        {
            {LR"(public: virtual long __cdecl XamlLauncher::ShowStartView(enum IMMERSIVELAUNCHERSHOWMETHOD,enum IMMERSIVELAUNCHERSHOWFLAGS))"},
            &XamlLauncher_ShowStartView_Original,
            XamlLauncher_ShowStartView_Hook,
        },
    };
    if (!WindhawkUtils::HookSymbols(module, hooks, ARRAYSIZE(hooks))) {
        Wh_Log(L"Не найдена функция показа «Пуска»");
        return FALSE;
    }
    // По этому имени Best Start узнаёт, что мод работает, и выключает свои запасные перехваты.
    g_mutex = CreateMutexW(nullptr, FALSE, kModMutex);
    return TRUE;
}

void Wh_ModUninit() {
    Wh_Log(L">");
    if (g_mutex) {
        CloseHandle(g_mutex);
        g_mutex = nullptr;
    }
}

void Wh_ModSettingsChanged() {
    LoadSettings();
}
