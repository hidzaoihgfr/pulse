# Fait glisser le fichier de la fenêtre « Dossier » jusqu'à la barre de Jarvis, comme une main.
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Threading;
public class Main2 {
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();
  public static void Aller(int x, int y, int a, int b) {
    SetProcessDPIAware(); SetCursorPos(x, y); Thread.Sleep(300); mouse_event(2, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(500);
    for (int i = 1; i <= 40; i++) { SetCursorPos(x + (a - x) * i / 40, y + (b - y) * i / 40); mouse_event(1, 1, 0, 0, UIntPtr.Zero); Thread.Sleep(25); }
    Thread.Sleep(900);
  }
  public static void Lacher() { mouse_event(4, 0, 0, 0, UIntPtr.Zero); }
}
"@
$x, $y, $a, $b = $args | ForEach-Object { [int]$_ }
[Main2]::Aller($x, $y, $a, $b)
if (Test-Path .github\essai\fenetre.ps1) { powershell -NoProfile -File .github\essai\fenetre.ps1 Jarvis -photo }
[Main2]::Lacher()
