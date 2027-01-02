       IDENTIFICATION DIVISION.
       PROGRAM-ID. BENCHDECIMAL.
      * Regression for Cobol Bench MONEY and its reduced findings:
      * fit on the receiving store, not the intermediate quotient.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 A        PIC 9(3)V99 VALUE 2.00.
       01 D        PIC 9(3)V99 VALUE 0.
       01 N        PIC 9(9) VALUE 7.
       01 Q        PIC 9(9) VALUE 0.
       01 R        PIC 9(9) VALUE 0.
       01 P        PIC 9(9)V99 VALUE 1137.29.
       01 BP       PIC 9(4) VALUE 325.
       01 DAILY    PIC 9(7)V99 VALUE 0.
       01 FEE      PIC 9(5)V99 VALUE 0.
       PROCEDURE DIVISION.
       MAIN-PARA.
           COMPUTE D = A / 3 + 0.005
           DISPLAY "INTERMEDIATE " D
           COMPUTE D ROUNDED = A / 3
           DISPLAY "ROUNDED " D
           COMPUTE Q = N / 2
           COMPUTE R = N - Q * 2
           DISPLAY "STORE " Q " REM " R
           COMPUTE R = N - (N / 2) * 2
           DISPLAY "EXPRESSION " R
           COMPUTE DAILY = P * BP / 3650000 + 0.005
           DISPLAY "DAILY " DAILY
           MOVE 12.34 TO DAILY
           COMPUTE FEE = DAILY * 15 / 1000 + 0.005
           DISPLAY "FEE " FEE
           STOP RUN.
