import dalvik.system.DexFile;
import dalvik.system.PathClassLoader;
import java.util.Collections;

/**
 * Loads every class of an APK on a device, so that its verifier sees all of them, and lists those it rejects.
 * A release can pass every test and still fall on a newer Android: D8 compiles it differently from the debug
 * build, and each Android verifies more strictly. Run it on the release APK with an emulator of the newest one:
 *
 *   javac -d out -classpath %ANDROID_HOME%/platforms/android-35/android.jar tools/VerifyAll.java
 *   d8 --min-api 26 --output verifyall.jar out/VerifyAll.class
 *   adb push verifyall.jar app.apk /data/local/tmp/
 *   adb shell CLASSPATH=/data/local/tmp/verifyall.jar app_process /system/bin VerifyAll /data/local/tmp/app.apk
 *
 * Exit code 1 means the app's own classes are not all accepted.
 */
public class VerifyAll {
    public static void main(String[] args) throws Exception {
        ClassLoader loader = new PathClassLoader(args[0], VerifyAll.class.getClassLoader().getParent());
        int all = 0, rejected = 0, ours = 0;
        for (String name : Collections.list(new DexFile(args[0]).entries())) {
            all++;
            try {
                Class.forName(name, true, loader);
            } catch (Throwable thrown) {
                // Initialisers that need a running app fail for their own reasons: only the verifier counts.
                for (Throwable cause = thrown; cause != null; cause = cause.getCause()) {
                    if (cause instanceof VerifyError) {
                        String said = String.valueOf(cause.getMessage());
                        int why = said.lastIndexOf(": [0x");
                        rejected++;
                        if (name.startsWith("ai.vetro.")) ours++;
                        System.out.println("REJECTED " + name + (why > 0 ? said.substring(why) : ""));
                        break;
                    }
                }
            }
        }
        System.out.println(all + " classes, " + rejected + " rejected, " + ours + " of them the app's own");
        System.exit(ours == 0 ? 0 : 1);
    }
}
