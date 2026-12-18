using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Reflection;
using System.Windows.Forms;
using System.Drawing;

[assembly: AssemblyTitle("Vetro Mind Setup")]
[assembly: AssemblyProduct("Vetro Mind")]
[assembly: AssemblyCompany("Vetro")]
[assembly: AssemblyVersion("0.3.0.0")]

internal static class WindowsSetup {
    // The interactive process stays at the original user's privilege level.
    // Only the Windows Installer process requests elevation.
    [STAThread]
    private static int Main() {
        Application.EnableVisualStyles();
        var dir = Directory.CreateDirectory(Path.Combine(Path.GetTempPath(), "VetroMind-" + Guid.NewGuid().ToString("N")));
        string package = Path.Combine(dir.FullName, "Vetro Mind.msi");
        try {
            using (var contents = Assembly.GetExecutingAssembly().GetManifestResourceStream("VetroMind.msi"))
            using (var output = new FileStream(package, FileMode.CreateNew, FileAccess.Write, FileShare.None)) {
                contents.CopyTo(output);
            }
            int status;
            using (File.Open(package, FileMode.Open, FileAccess.Read, FileShare.Read))
            using (var installer = Process.Start(new ProcessStartInfo {
                FileName = Path.Combine(Environment.SystemDirectory, "msiexec.exe"),
                Arguments = "/i \"" + package + "\" /passive /norestart",
                UseShellExecute = true, Verb = "runas",
                WorkingDirectory = Environment.SystemDirectory
            })) {
                installer.WaitForExit();
                status = installer.ExitCode;
            }
            if (status == 1602) return status;
            if (status != 0 && status != 3010) throw new Win32Exception(status);
            var exe = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "Vetro Mind", "Vetro Mind.exe");
            using (var dialog = new Form()) {
                dialog.Text = "Vetro Mind";
                dialog.AutoScaleMode = AutoScaleMode.Dpi;
                dialog.ClientSize = new Size(445, 184);
                dialog.Font = new Font("Segoe UI", 10);
                dialog.FormBorderStyle = FormBorderStyle.FixedDialog;
                dialog.MaximizeBox = dialog.MinimizeBox = false;
                dialog.StartPosition = FormStartPosition.CenterScreen;
                dialog.BackColor = Color.White;
                bool ru = System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "ru";
                dialog.Controls.Add(new Label { Text = ru ? "Vetro Mind установлен" : "Vetro Mind is installed",
                    Left = 21, Top = 21, AutoSize = true, Font = new Font("Segoe UI", 15, FontStyle.Bold) });
                var run = new CheckBox { Text = ru ? "Открыть Vetro Mind после установки" : "Open Vetro Mind after installation",
                    Left = 26, Top = 76, AutoSize = true, Checked = status == 0, Enabled = status == 0 && File.Exists(exe) };
                if (status == 3010) run.Text = ru ? "Требуется перезагрузка" : "Restart required";
                var done = new Button { Text = ru ? "Готово" : "Finish", Left = 310, Top = 125,
                    Width = 110, Height = 36, DialogResult = DialogResult.OK };
                dialog.Controls.Add(run);
                dialog.Controls.Add(done);
                dialog.AcceptButton = done;
                if (dialog.ShowDialog() == DialogResult.OK && run.Enabled && run.Checked)
                    Process.Start(new ProcessStartInfo(exe) { WorkingDirectory = Path.GetDirectoryName(exe) });
            }
            return status;
        } catch (Win32Exception exception) {
            if (exception.NativeErrorCode != 1223)
                MessageBox.Show(exception.Message, "Vetro Mind", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return exception.NativeErrorCode;
        } catch (Exception exception) {
            MessageBox.Show(exception.Message, "Vetro Mind", MessageBoxButtons.OK, MessageBoxIcon.Error);
            return 1;
        } finally {
            try { File.Delete(package); dir.Delete(); } catch (IOException) { }
        }
    }
}
