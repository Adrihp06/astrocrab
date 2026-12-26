import nom.tam.fits.FitsDate;

/** Does nom.tam.fits understand this DATE-OBS text? java DateTest "30/04/97 GMT" ... prints one line per argument. */
public class DateTest {
    public static void main(String[] a) {
        for (String s : a) {
            try {
                FitsDate d = new FitsDate(s);
                System.out.println(s + " => year " + d.toDate() + " | " + d.toString());
            } catch (Throwable e) {
                System.out.println(s + " => ERROR " + e.getClass().getSimpleName() + ": " + e.getMessage());
            }
        }
    }
}
