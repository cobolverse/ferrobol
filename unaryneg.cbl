       IDENTIFICATION DIVISION.
       PROGRAM-ID. UNARYNEG.
      * Unary minus in COMPUTE. It used to lower to (-1) * x, and the
      * scaled multiply turned COMPUTE X = -5 into -0.05.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 X PIC S9(3)V99.
       01 Y PIC S9(3)V99 VALUE 2.
       PROCEDURE DIVISION.
           COMPUTE X = -5
           DISPLAY X
           COMPUTE X = Y * -3
           DISPLAY X
           COMPUTE X = -Y
           DISPLAY X
           COMPUTE X = -(Y + 1.5) * 2
           DISPLAY X
           STOP RUN.
