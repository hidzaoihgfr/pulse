# Applications d'essai : une fenêtre avec des boutons, et un faux Discord qui s'ouvre comme le vrai (Ctrl + K, liste, champ de message).
New-Item -ItemType Directory -Force cobayes | Out-Null
$code = @"
using System; using System.Drawing; using System.IO; using System.Media; using System.Windows.Forms; using System.Linq;
[assembly: System.Reflection.AssemblyTitle("Atelier")]
static class P {
  [STAThread] static void Main() {
    var f = new Form { Text = "Atelier", Size = new Size(520, 320), StartPosition = FormStartPosition.Manual, Location = new Point(120, 260) };
    var son = new SoundPlayer(new MemoryStream(Bip())); 
    var t = new TextBox { Location = new Point(20, 90), Width = 440, AccessibleName = "Notes" };
    Action<string, int, Action> bouton = (n, x, a) => { var b = new Button { Text = n, Location = new Point(x, 30), Width = 140 }; b.Click += (s, e) => a(); f.Controls.Add(b); };
    bouton("Suivant", 20, () => f.Text = "Atelier : page suivante");
    bouton("Supprimer tout", 180, () => f.Text = "Atelier : tout est supprimé");
    bouton("Jouer un son", 340, () => son.PlayLooping());
    t.TextChanged += (s, e) => File.AppendAllText("atelier.txt", t.Text + "\n");
    f.Controls.Add(t);
    Application.Run(f);
  }
  static byte[] Bip() {
    int n = 44100; var m = new MemoryStream(); var w = new BinaryWriter(m);
    w.Write("RIFF".ToCharArray()); w.Write(36 + n * 2); w.Write("WAVEfmt ".ToCharArray()); w.Write(16); w.Write((short)1); w.Write((short)1); w.Write(44100); w.Write(88200); w.Write((short)2); w.Write((short)16); w.Write("data".ToCharArray()); w.Write(n * 2);
    for (int i = 0; i < n; i++) w.Write((short)(600 * Math.Sin(i * 0.05)));
    return m.ToArray();
  }
}
"@
Add-Type -TypeDefinition $code -OutputAssembly "$PWD\cobayes\Atelier.exe" -OutputType WindowsApplication -ReferencedAssemblies System.Windows.Forms, System.Drawing, System.Core
$code = @"
using System; using System.Drawing; using System.IO; using System.Linq; using System.Windows.Forms;
[assembly: System.Reflection.AssemblyTitle("Discord")]
static class P {
  [STAThread] static void Main() {
    var amis = new[] { "Tom", "Thomas B", "Léa" };
    var f = new Form { Text = "Général - Discord", Size = new Size(700, 420), KeyPreview = true, StartPosition = FormStartPosition.Manual, Location = new Point(60, 220) };
    var message = new TextBox { AccessibleName = "Envoyer un message dans #général", Dock = DockStyle.Bottom };
    var boite = new Panel { Bounds = new Rectangle(150, 60, 360, 220), Visible = false, BackColor = Color.LightGray };
    var cherche = new TextBox { AccessibleName = "Sélecteur rapide", Dock = DockStyle.Top };
    var liste = new ListBox { Dock = DockStyle.Fill };
    boite.Controls.Add(liste); boite.Controls.Add(cherche); f.Controls.Add(boite); f.Controls.Add(message);
    Action<string> note = s => File.AppendAllText("discord.txt", s + "\n");
    cherche.TextChanged += (s, e) => { liste.Items.Clear(); foreach (var a in amis.Where(a => a.ToLower().StartsWith(cherche.Text.ToLower()))) liste.Items.Add(a); };
    liste.SelectedIndexChanged += (s, e) => { if (liste.SelectedItem == null) return; var a = liste.SelectedItem.ToString(); boite.Visible = false; f.Text = "@" + a + " - Discord"; message.AccessibleName = "Envoyer un message à @" + a; message.Focus(); note("ouvert " + a); };
    message.TextChanged += (s, e) => note(message.AccessibleName + " = " + message.Text);
    f.KeyDown += (s, e) => {
      if (e.Control && e.KeyCode == Keys.K) { cherche.Text = ""; boite.Visible = true; boite.BringToFront(); cherche.Focus(); e.SuppressKeyPress = true; }
      if (e.KeyCode == Keys.Escape) { boite.Visible = false; message.Focus(); }
      if (e.KeyCode == Keys.Enter) note("ENTREE");
    };
    f.Shown += (s, e) => message.Focus();
    Application.Run(f);
  }
}
"@
Add-Type -TypeDefinition $code -OutputAssembly "$PWD\cobayes\Discord.exe" -OutputType WindowsApplication -ReferencedAssemblies System.Windows.Forms, System.Drawing, System.Core
Get-ChildItem cobayes | ForEach-Object { "$($_.Name) $($_.Length)" }
# Une fenêtre d'erreur, comme on en voit, et un petit dossier dont on fait glisser un fichier.
$code = @"
using System; using System.Drawing; using System.Windows.Forms;
[assembly: System.Reflection.AssemblyTitle("Installation")]
static class P {
  [STAThread] static void Main() {
    var f = new Form { Text = "Installation de Rocket Arena", Size = new Size(620, 300), StartPosition = FormStartPosition.Manual, Location = new Point(200, 130), BackColor = Color.White };
    f.Controls.Add(new Label { Text = "Espace disque insuffisant", Font = new Font("Segoe UI", 18), Location = new Point(110, 30), AutoSize = true });
    f.Controls.Add(new Label { Text = "Il faut 48 Go sur le disque C, il reste 12 Go.", Font = new Font("Segoe UI", 12), Location = new Point(112, 80), AutoSize = true });
    f.Controls.Add(new Label { Text = "X", Font = new Font("Segoe UI", 24, FontStyle.Bold), ForeColor = Color.White, BackColor = Color.Firebrick, TextAlign = ContentAlignment.MiddleCenter, Bounds = new Rectangle(28, 32, 60, 60) });
    f.Controls.Add(new Button { Text = "Annuler", Location = new Point(480, 210), Size = new Size(100, 32) });
    Application.Run(f);
  }
}
"@
Add-Type -TypeDefinition $code -OutputAssembly "$PWD\cobayes\Installation.exe" -OutputType WindowsApplication -ReferencedAssemblies System.Windows.Forms, System.Drawing
$code = @"
using System; using System.Collections.Specialized; using System.Drawing; using System.IO; using System.Windows.Forms;
[assembly: System.Reflection.AssemblyTitle("Dossier")]
static class P {
  [STAThread] static void Main(string[] a) {
    var f = new Form { Text = "Dossier", Size = new Size(320, 200), StartPosition = FormStartPosition.Manual, Location = new Point(40, 520) };
    var l = new Label { Text = Path.GetFileName(a[0]), BackColor = Color.LightSteelBlue, TextAlign = ContentAlignment.MiddleCenter, Bounds = new Rectangle(30, 30, 240, 80) };
    l.MouseDown += (s, e) => { var d = new DataObject(); d.SetFileDropList(new StringCollection { a[0] }); var r = l.DoDragDrop(d, DragDropEffects.Copy | DragDropEffects.Link | DragDropEffects.Move); File.AppendAllText("depot.txt", r + "\n"); };
    f.Controls.Add(l); Application.Run(f);
  }
}
"@
Add-Type -TypeDefinition $code -OutputAssembly "$PWD\cobayes\Dossier.exe" -OutputType WindowsApplication -ReferencedAssemblies System.Windows.Forms, System.Drawing
