       IDENTIFICATION DIVISION.
       PROGRAM-ID. CONFORM27.
      * Items of issue 27 (cobol-conformance): INSPECT TALLYING adds to
      * its counter, STRING keeps what it doesn't write, FUNCTION INTEGER
      * rounds down, NUMVAL takes a trailing sign, a number moved to or
      * compared with text goes as its digits.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 S  PIC X(10) VALUE "  AABAA".
       01 C1 PIC 99 VALUE 0.
       01 C2 PIC 99 VALUE 5.
       01 A  PIC X(6) VALUE "AB CD ".
       01 R  PIC X(12) VALUE ALL "*".
       01 NI PIC S99.
       01 NA PIC X(9) VALUE "  12.50 -".
       01 NV PIC S99V99.
       01 N  PIC 9(4) VALUE 42.
       01 X  PIC X(6).
       01 Y  PIC X(4) VALUE "0123".
       01 M  PIC 9(3).
       01 K  PIC 9(3) VALUE 42.
       01 KX PIC X(3) VALUE "042".
       01 KY PIC X(3) VALUE "42 ".
       PROCEDURE DIVISION.
           INSPECT S TALLYING C1 FOR ALL "A".
           INSPECT S TALLYING C2 FOR LEADING " ".
           DISPLAY C1 " " C2.
           STRING A DELIMITED BY SPACE
                  "/" DELIMITED BY SIZE
                  A DELIMITED BY SIZE
                  INTO R.
           DISPLAY "[" R "]".
           COMPUTE NI = FUNCTION INTEGER(-2.5).
           DISPLAY NI.
           COMPUTE NI = FUNCTION INTEGER(2.5).
           DISPLAY NI.
           COMPUTE NI = FUNCTION INTEGER-PART(-2.5).
           DISPLAY NI.
           COMPUTE NV = FUNCTION NUMVAL(NA).
           DISPLAY NV.
           MOVE N TO X.
           MOVE Y TO M.
           DISPLAY "[" X "][" M "]".
           IF K = KX DISPLAY "EQUAL" ELSE DISPLAY "DIFFER".
           IF K = KY DISPLAY "EQUAL" ELSE DISPLAY "DIFFER".
           IF "042" = K DISPLAY "EQUAL" ELSE DISPLAY "DIFFER".
           STOP RUN.
