      * Arithmetic the benchmark and fuzzer issues (#2, #3) list as
      * missing: table elements in ADD and friends, DIVIDE ... REMAINDER,
      * ON SIZE ERROR, WHEN ... THRU / NOT / ANY, VALUE on OCCURS.
       IDENTIFICATION DIVISION.
       PROGRAM-ID. ARITHGAPS.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A PIC 9(3) VALUE 400.
       01 B PIC 9(3) VALUE 5.
       01 Q PIC 9(3).
       01 R PIC 9(3).
       01 QD PIC 9V9.
       01 RM PIC 9V99.
       01 QR PIC 9.
       01 D PIC S9V99 VALUE 0.
       01 TB. 05 C PIC 99 OCCURS 3 VALUE 50.
       01 I PIC 9 VALUE 2.
       01 T PIC 9(3) VALUE 0.
       01 K PIC 99.
       01 CX PIC X VALUE "m".
       PROCEDURE DIVISION.
           ADD C(1) C(I) TO T
           DISPLAY "T " T
           SUBTRACT 7 FROM C(I)
           MULTIPLY 2 BY C(3)
           DIVIDE 4 INTO C(1)
           DISPLAY "C " C(1) " " C(2) " " C(3)
           DIVIDE 17 BY 5 GIVING Q REMAINDER R
           DISPLAY Q " " R
           DIVIDE 5 INTO 17 GIVING Q REMAINDER R
           DISPLAY Q " " R
           DIVIDE 7 BY 3 GIVING QD REMAINDER RM
           DISPLAY QD " " RM
           DIVIDE 17 BY 5 GIVING QR ROUNDED REMAINDER R
           DISPLAY QR " " R
           COMPUTE B = A * 3 ON SIZE ERROR DISPLAY "SE1 " B
               NOT ON SIZE ERROR DISPLAY "OK1 " B END-COMPUTE
           COMPUTE B = A * 2 ON SIZE ERROR DISPLAY "SE2 " B
               NOT ON SIZE ERROR DISPLAY "OK2 " B END-COMPUTE
           ADD 600 TO A ON SIZE ERROR DISPLAY "SE3 " A END-ADD
           ADD 90 TO C(1) ON SIZE ERROR DISPLAY "SE4 " C(1) END-ADD
           ADD 40 TO C(2) NOT ON SIZE ERROR DISPLAY "OK5 " C(2) END-ADD
           MULTIPLY 3 BY B ON SIZE ERROR DISPLAY "SE6 " B END-MULTIPLY
           COMPUTE D = -9.999 ON SIZE ERROR DISPLAY "SE7" END-COMPUTE
           DISPLAY D
           COMPUTE D ROUNDED = -9.999 ON SIZE ERROR DISPLAY "SE8 " D
           END-COMPUTE
           PERFORM VARYING K FROM 0 BY 4 UNTIL K > 20
               EVALUATE K
                   WHEN 0
                       DISPLAY K " zero"
                   WHEN 1 THRU 9
                   WHEN 15
                       DISPLAY K " small or 15"
                   WHEN NOT 20
                       DISPLAY K " not 20"
                   WHEN ANY
                       DISPLAY K " any"
               END-EVALUATE
           END-PERFORM
           EVALUATE CX
               WHEN "a" THRU "f" DISPLAY "a-f"
               WHEN "g" THRU "z" DISPLAY "g-z"
           END-EVALUATE
           STOP RUN.
